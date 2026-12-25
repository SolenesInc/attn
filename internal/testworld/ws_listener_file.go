package testworld

import (
	"errors"
	"os"
	"syscall"

	"golang.org/x/sys/unix"
)

// wsListenerFile is the stack's WebSocket listener for a child to inherit. TCPListener.File would make the listener
// blocking for every process that has it when the child starts, and a daemon on an async runtime that already accepts
// from it would then hang in accept.
func (s *Stack) wsListenerFile() (*os.File, error) {
	raw, err := s.wsListener.SyscallConn()
	if err != nil {
		return nil, err
	}
	fd := -1
	var dupErr error
	err = raw.Control(func(listener uintptr) {
		fd, dupErr = unix.FcntlInt(listener, syscall.F_DUPFD_CLOEXEC, 0)
	})
	if err := errors.Join(err, dupErr); err != nil {
		return nil, err
	}
	return os.NewFile(uintptr(fd), "ws-listener"), nil
}
