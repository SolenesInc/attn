package main_test

import (
	"io"
	"net"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/testworld"
)

func TestADaemonHangsUpOnABridgePeerThatNeverAnswers(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Start()
	for _, socket := range []string{"bridge.sock", "reverse-bridge.sock"} {
		silent, err := net.Dial("unix", filepath.Join(s.Dir, socket))
		if err != nil {
			t.Fatal(err)
		}
		defer silent.Close()
		s.AwaitArmed(bridge.AnswerTimer)
		s.FirePending(bridge.AnswerTimer)
		if n, err := io.Copy(io.Discard, silent); n != 0 || err != nil {
			t.Fatalf("%s sent a silent peer %d bytes and ended with %v, want it to hang up", socket, n, err)
		}
	}
}
