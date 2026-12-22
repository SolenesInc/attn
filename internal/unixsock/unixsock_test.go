package unixsock

import (
	"path/filepath"
	"strings"
	"testing"
)

func TestSocketsKeptOutsideTheDataFolderFitASocketPathHoweverLongTheFolderIs(t *testing.T) {
	const macOSLimit = 104
	dataDir := "/" + strings.Repeat("d", 4*macOSLimit)
	for _, dir := range SocketDirs(dataDir) {
		if socket := filepath.Join(dir, "t-0123456789abcdef.sock.listen"); len(socket) >= macOSLimit {
			t.Errorf("%s is %d bytes long, want fewer than %d", socket, len(socket), macOSLimit)
		}
	}
}
