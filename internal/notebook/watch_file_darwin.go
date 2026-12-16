//go:build darwin

package notebook

import (
	"path/filepath"
	"sync"

	"golang.org/x/sys/unix"
)

const (
	dirEntryVnodeFlags = unix.NOTE_RENAME | unix.NOTE_DELETE | unix.NOTE_REVOKE
	dirVnodeFlags      = unix.NOTE_WRITE | unix.NOTE_RENAME | unix.NOTE_DELETE | unix.NOTE_REVOKE
	fileVnodeFlags     = unix.NOTE_WRITE | unix.NOTE_EXTEND | unix.NOTE_ATTRIB | unix.NOTE_RENAME | unix.NOTE_DELETE | unix.NOTE_REVOKE
)

type fileSig struct {
	exists  bool
	dev     int64
	ino     uint64
	size    int64
	mode    uint16
	modSec  int64
	modNsec int64
}

func readFileSig(path string) fileSig {
	var st unix.Stat_t
	if err := unix.Lstat(path, &st); err != nil {
		return fileSig{}
	}
	sig := fileSig{exists: true, dev: int64(st.Dev), ino: st.Ino, mode: st.Mode}
	if st.Mode&unix.S_IFMT != unix.S_IFDIR {
		sig.size, sig.modSec, sig.modNsec = st.Size, st.Mtim.Sec, st.Mtim.Nsec
	}
	return sig
}

type kqueueFileBackend struct {
	filePath  string
	kq        int
	dirFD     int
	fileFD    int
	wakeR     int
	wakeW     int
	lastSig   fileSig
	changes   chan treeEvent
	done      chan struct{}
	stopped   chan struct{}
	closeOnce sync.Once
}

func fileWatchKey(filePath string) string { return filePath }

func newFileBackend(filePath string) (treeBackend, error) {
	dir := filepath.Dir(filePath)
	kq, err := unix.Kqueue()
	if err != nil {
		return nil, err
	}
	unix.CloseOnExec(kq)

	var wake [2]int
	if err := unix.Pipe(wake[:]); err != nil {
		_ = unix.Close(kq)
		return nil, err
	}
	unix.CloseOnExec(wake[0])
	unix.CloseOnExec(wake[1])

	dirFD, err := unix.Open(dir, unix.O_EVTONLY|unix.O_CLOEXEC, 0)
	if err != nil {
		_ = unix.Close(wake[0])
		_ = unix.Close(wake[1])
		_ = unix.Close(kq)
		return nil, err
	}

	b := &kqueueFileBackend{
		filePath: filePath,
		kq:       kq,
		dirFD:    dirFD,
		fileFD:   -1,
		wakeR:    wake[0],
		wakeW:    wake[1],
		lastSig:  readFileSig(filePath),
		changes:  make(chan treeEvent),
		done:     make(chan struct{}),
		stopped:  make(chan struct{}),
	}

	regs := []unix.Kevent_t{
		{
			Ident:  uint64(b.wakeR),
			Filter: unix.EVFILT_READ,
			Flags:  unix.EV_ADD | unix.EV_ENABLE,
		},
		{
			Ident:  uint64(b.dirFD),
			Filter: unix.EVFILT_VNODE,
			Flags:  unix.EV_ADD | unix.EV_ENABLE | unix.EV_CLEAR,
			Fflags: dirVnodeFlags,
		},
	}
	if _, err := unix.Kevent(b.kq, regs, nil, nil); err != nil {
		_ = unix.Close(dirFD)
		_ = unix.Close(wake[0])
		_ = unix.Close(wake[1])
		_ = unix.Close(kq)
		return nil, err
	}
	b.reopenFileFD()
	go b.loop()
	return b, nil
}

func (b *kqueueFileBackend) events() <-chan treeEvent { return b.changes }

func (b *kqueueFileBackend) Close() error {
	b.closeOnce.Do(func() {
		close(b.done)
		_, _ = unix.Write(b.wakeW, []byte{1})
		<-b.stopped
		_ = unix.Close(b.wakeW)
	})
	<-b.stopped
	return nil
}

func (b *kqueueFileBackend) reopenFileFD() {
	if b.fileFD >= 0 {
		_ = unix.Close(b.fileFD)
		b.fileFD = -1
	}
	fd, err := unix.Open(b.filePath, unix.O_EVTONLY|unix.O_CLOEXEC, 0)
	if err != nil {
		return
	}
	flags := uint32(fileVnodeFlags)
	if isDir(b.filePath) {
		flags = dirEntryVnodeFlags
	}
	reg := []unix.Kevent_t{{
		Ident:  uint64(fd),
		Filter: unix.EVFILT_VNODE,
		Flags:  unix.EV_ADD | unix.EV_ENABLE | unix.EV_CLEAR,
		Fflags: flags,
	}}
	if _, err := unix.Kevent(b.kq, reg, nil, nil); err != nil {
		_ = unix.Close(fd)
		return
	}
	b.fileFD = fd
}

func (b *kqueueFileBackend) loop() {
	defer func() {
		if b.fileFD >= 0 {
			_ = unix.Close(b.fileFD)
		}
		_ = unix.Close(b.dirFD)
		_ = unix.Close(b.wakeR)
		_ = unix.Close(b.kq)
		close(b.changes)
		close(b.stopped)
	}()

	var events [4]unix.Kevent_t
	for {
		n, err := unix.Kevent(b.kq, nil, events[:], nil)
		if err != nil {
			if err == unix.EINTR {
				continue
			}
			return
		}
		changed := false
		reopen := false
		for _, ev := range events[:n] {
			switch int(ev.Ident) {
			case b.wakeR:
				return
			case b.dirFD:
				if ev.Fflags&(unix.NOTE_DELETE|unix.NOTE_RENAME|unix.NOTE_REVOKE) != 0 {
					return
				}
				sig := readFileSig(b.filePath)
				if sig != b.lastSig {
					if !sig.exists || b.fileFD < 0 || sig.ino != b.lastSig.ino || sig.dev != b.lastSig.dev {
						reopen = true
					}
					b.lastSig = sig
					changed = true
				}
			default:
				if b.fileFD >= 0 && int(ev.Ident) == b.fileFD {
					changed = true
					if ev.Fflags&(unix.NOTE_DELETE|unix.NOTE_RENAME|unix.NOTE_REVOKE) != 0 {
						reopen = true
					}
					b.lastSig = readFileSig(b.filePath)
				}
			}
		}
		if reopen {
			b.reopenFileFD()
		}
		if changed {
			select {
			case b.changes <- treeEvent{Path: b.filePath}:
			case <-b.done:
				return
			}
		}
	}
}
