package unixsock

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"syscall"
)

type SocketDirKind string

const (
	ClaudeModSockets    SocketDirKind = "cm"
	CodexServerSockets  SocketDirKind = "cx"
	OpenCodeViewSockets SocketDirKind = "oc"
)

var socketDirKinds = []SocketDirKind{ClaudeModSockets, CodexServerSockets, OpenCodeViewSockets}

func SocketDir(kind SocketDirKind, dataDir string) string {
	sum := sha256.Sum256([]byte(dataDir))
	return filepath.Join("/tmp", "attn-"+string(kind)+"-"+hex.EncodeToString(sum[:8]))
}

func SocketDirs(dataDir string) []string {
	dirs := make([]string, 0, len(socketDirKinds))
	for _, kind := range socketDirKinds {
		dirs = append(dirs, SocketDir(kind, dataDir))
	}
	return dirs
}

func EnsurePrivateDir(dir string) error {
	if err := os.Mkdir(dir, 0o700); err != nil && !errors.Is(err, os.ErrExist) {
		return err
	}
	info, err := os.Lstat(dir)
	if err != nil {
		return err
	}
	if owner, ok := info.Sys().(*syscall.Stat_t); !info.IsDir() || !ok || int(owner.Uid) != os.Getuid() {
		return fmt.Errorf("the socket directory %s is not a directory of this user", dir)
	}
	return os.Chmod(dir, 0o700)
}

func ListenAtomically(path string) (net.Listener, error) {
	staging := path + ".listen"
	os.Remove(staging)
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: staging, Net: "unix"})
	if err != nil {
		return nil, err
	}
	listener.SetUnlinkOnClose(false)
	os.Remove(path)
	if err := os.Rename(staging, path); err != nil {
		listener.Close()
		os.Remove(staging)
		return nil, err
	}
	return listener, nil
}
