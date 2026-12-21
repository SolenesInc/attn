package bridge_test

import (
	"errors"
	"io"
	"net"
	"strings"
	"sync"
	"testing"
	"testing/synctest"

	"github.com/victorarias/attn/internal/bridge"
	"golang.org/x/crypto/ssh"
)

type byteByByteReader struct {
	net.Conn
}

func (c byteByByteReader) Read(p []byte) (int, error) {
	if len(p) > 1 {
		p = p[:1]
	}
	return c.Conn.Read(p)
}

type firstByteRecorder struct {
	net.Conn
	once  sync.Once
	first byte
	seen  bool
}

func (c *firstByteRecorder) Write(p []byte) (int, error) {
	if len(p) > 0 {
		c.once.Do(func() {
			c.first = p[0]
			c.seen = true
		})
	}
	return c.Conn.Write(p)
}

func TestAnsweringSideSelectsTransportByFirstByte(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		w := pair(t, "ssh")
		served := make(chan error, 4)
		w.cfg.OnError = func(err error) { served <- err }
		w.start()

		raw, err := w.network.Dial(w.ctx)
		if err != nil {
			t.Fatal(err)
		}
		tlsWire := &firstByteRecorder{Conn: raw}
		cfg := bridge.DialConfig{Conn: tlsWire, Self: home}
		bridge.UseLinkedTransport(&cfg)
		client, _, err := bridge.Dial(w.ctx, cfg)
		if err != nil {
			t.Fatalf("TLS dial to first-byte server: %v", err)
		}
		if !tlsWire.seen || tlsWire.first != 0x16 {
			t.Fatalf("TLS dial first byte = 0x%02x (seen=%v), want 0x16", tlsWire.first, tlsWire.seen)
		}
		<-w.server
		_ = client.Close()

		raw, err = w.network.Dial(w.ctx)
		if err != nil {
			t.Fatal(err)
		}
		sshWire := &firstByteRecorder{Conn: raw}
		other := home
		other.Build.Version = "older"
		sshCfg := bridge.DialConfig{Conn: sshWire, Self: other, SSH: true}
		bridge.UseLinkedTransport(&sshCfg)
		_, _, err = bridge.Dial(w.ctx, sshCfg)
		if !sshWire.seen || sshWire.first != 'S' {
			t.Fatalf("SSH dial first byte = 0x%02x (seen=%v), want 'S'", sshWire.first, sshWire.seen)
		}
		var refusal *bridge.Refusal
		if !errors.As(err, &refusal) || refusal.Reason != "build" {
			t.Fatalf("SSH dial to first-byte server = %v, want build refusal", err)
		}
		if err := <-served; !errors.As(err, &refusal) || refusal.Reason != "build" {
			t.Fatalf("server saw %v on SSH dial, want build refusal", err)
		}

		raw, err = w.network.Dial(w.ctx)
		if err != nil {
			t.Fatal(err)
		}
		fragCfg := bridge.DialConfig{Conn: byteByByteReader{raw}, Self: home}
		bridge.UseLinkedTransport(&fragCfg)
		fragClient, _, err := bridge.Dial(w.ctx, fragCfg)
		if err != nil {
			t.Fatalf("fragmented TLS dial to first-byte server: %v", err)
		}
		<-w.server
		_ = fragClient.Close()

		raw, err = w.network.Dial(w.ctx)
		if err != nil {
			t.Fatal(err)
		}
		defer raw.Close()
		if _, err := raw.Write([]byte{0x42}); err != nil {
			t.Fatal(err)
		}
		var buf [1]byte
		if n, err := raw.Read(buf[:]); n != 0 || !errors.Is(err, io.EOF) {
			t.Fatalf("read after unexpected first byte = (%d, %v), want (0, EOF)", n, err)
		}
		if err := <-served; err == nil {
			t.Fatal("server reported no error on unexpected first byte")
		}
		select {
		case <-w.server:
			t.Fatal("server admitted a connection with an unexpected first byte")
		default:
		}
	})
}

func TestLinkedDialToSSHPeerReturnsBuildRefusal(t *testing.T) {
	for _, fragmented := range []bool{false, true} {
		name := "whole"
		if fragmented {
			name = "fragmented"
		}
		t.Run(name, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				w := pair(t, "linked")
				signer, err := ssh.NewSignerFromKey(testKey(t))
				if err != nil {
					t.Fatal(err)
				}
				serverDone := make(chan struct{})
				go func() {
					defer close(serverDone)
					raw, err := w.network.Accept()
					if err != nil {
						return
					}
					defer raw.Close()
					cfg := &ssh.ServerConfig{NoClientAuth: true}
					cfg.AddHostKey(signer)
					_, _, _, _ = ssh.NewServerConn(raw, cfg)
				}()

				raw, err := w.network.Dial(w.ctx)
				if err != nil {
					t.Fatal(err)
				}
				if fragmented {
					raw = byteByByteReader{raw}
				}
				cfg := bridge.DialConfig{Conn: raw, Self: home}
				bridge.UseLinkedTransport(&cfg)
				conn, seen, err := bridge.Dial(w.ctx, cfg)
				if conn != nil {
					_ = conn.Close()
				}
				var refusal *bridge.Refusal
				if !errors.As(err, &refusal) || refusal.Reason != "build" || !strings.Contains(refusal.Detail, "choose Update") {
					t.Fatalf("linked dial to SSH server = %v, want build refusal telling the user to choose Update", err)
				}
				if seen != nil {
					t.Fatalf("seen pin = %+v, want nil when peer spoke SSH", seen)
				}
				<-serverDone
			})
		})
	}
}
