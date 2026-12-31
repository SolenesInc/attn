package unixsock

import (
	"crypto/sha256"
	"encoding/hex"
	"path/filepath"
)

type SocketDirKind string

const (
	AttnxServerSockets  SocketDirKind = "ax"
	ClaudeModSockets    SocketDirKind = "cm"
	CodexServerSockets  SocketDirKind = "cx"
	OpenCodeViewSockets SocketDirKind = "oc"
)

var socketDirKinds = []SocketDirKind{AttnxServerSockets, ClaudeModSockets, CodexServerSockets, OpenCodeViewSockets}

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
