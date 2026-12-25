package testworld

import "fmt"

const bashFileSizeBlock = 1024

// StartWritingFilesOfAtMost starts the daemon unable to write a file past bytes, rounded down to whole
// kibibytes. Only the daemon and what it spawns carry the limit, not the test process.
func (s *Stack) StartWritingFilesOfAtMost(bytes uint64) {
	s.T.Helper()
	s.launchWritingFilesOfAtMost(bytes)
	s.checkStarted()
}

func (s *Stack) launchWritingFilesOfAtMost(bytes uint64) {
	s.T.Helper()
	s.fileSizeLimitBlocks = bytes / bashFileSizeBlock
	defer func() { s.fileSizeLimitBlocks = 0 }()
	s.launch()
}

func (s *Stack) daemonCommand() (string, []string) {
	binary := s.daemonBinary()
	if s.fileSizeLimitBlocks == 0 {
		return binary, []string{"daemon"}
	}
	return "/bin/bash", []string{"-c", fmt.Sprintf(`ulimit -f %d && exec "$0" daemon`, s.fileSizeLimitBlocks), binary}
}
