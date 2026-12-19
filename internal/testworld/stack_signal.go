package testworld

import (
	"os"
	"syscall"
)

func (s *Stack) Signal(signal os.Signal) {
	s.T.Helper()
	if s.daemon == nil {
		s.T.Fatal("Signal: daemon is not running")
	}
	if signal == syscall.SIGSTOP {
		s.clock.Stopped(s.daemon.Pid, true)
	}
	if err := s.daemon.Signal(signal); err != nil {
		s.T.Fatal(err)
	}
	if signal == syscall.SIGCONT {
		s.clock.Stopped(s.daemon.Pid, false)
	}
}
