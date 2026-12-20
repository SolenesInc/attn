package testworld

import (
	"net"
	"strconv"
)

// ServeDiagnostics has each daemon the stack starts from now on serve its diagnostics as if ATTN_PPROF named host, on
// a loopback port the stack holds across restarts.
func (s *Stack) ServeDiagnostics(host string) {
	s.T.Helper()
	s.diagHost = host
	if s.diag != nil {
		return
	}
	listener, err := net.ListenTCP("tcp", &net.TCPAddr{IP: net.ParseIP("127.0.0.1")})
	if err != nil {
		s.T.Fatal(err)
	}
	s.diag = listener
	s.T.Cleanup(func() { _ = listener.Close() })
}

func (s *Stack) DiagnosticsPort() string {
	return strconv.Itoa(s.diag.Addr().(*net.TCPAddr).Port)
}
