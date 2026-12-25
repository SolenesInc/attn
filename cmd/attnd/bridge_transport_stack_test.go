package main_test

import (
	"bufio"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/json"
	"errors"
	"io"
	"net"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
	"golang.org/x/crypto/ssh"
)

type firstReadByteConn struct {
	net.Conn
	once  sync.Once
	first byte
	seen  bool
}

func (c *firstReadByteConn) Read(p []byte) (int, error) {
	n, err := c.Conn.Read(p)
	if n > 0 {
		c.once.Do(func() {
			c.first = p[0]
			c.seen = true
		})
	}
	return n, err
}

func TestDaemonBridgeTransportSelectionTable(t *testing.T) {
	t.Parallel()
	sshEnv := testworld.NewSSH(t)
	home := testworld.NewStack(t)
	sshEnv.Use(home.World)
	home.Start()
	app := home.App()
	build := testworld.AttnBuild(t)

	t.Run("forward-dial-to-ssh-peer-returns-build-refusal", func(t *testing.T) {
		machine := sshEnv.RouteScripted("ssh-outpost")
		_, rawKey, err := ed25519.GenerateKey(rand.Reader)
		if err != nil {
			t.Fatal(err)
		}
		signer, err := ssh.NewSignerFromKey(rawKey)
		if err != nil {
			t.Fatal(err)
		}
		firstBytes := make(chan byte, 1)
		done := make(chan struct{})
		go func() {
			defer close(done)
			for {
				raw, err := machine.Bridges.Accept()
				if err != nil {
					return
				}
				go func(c net.Conn) {
					defer c.Close()
					var b [1]byte
					if _, err := io.ReadFull(c, b[:]); err != nil {
						return
					}
					select {
					case firstBytes <- b[0]:
					default:
					}
					cfg := &ssh.ServerConfig{NoClientAuth: true}
					cfg.AddHostKey(signer)
					_, _, _, _ = ssh.NewServerConn(c, cfg)
				}(raw)
			}
		}()
		t.Cleanup(func() {
			_ = machine.Bridges.Close()
			<-done
		})

		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "ssh-outpost", Destination: "ssh-outpost"})
		row := outpostState(app, "ssh-outpost", protocol.OutpostStateRefused)
		firstByte := <-firstBytes
		if firstByte != 0x16 {
			t.Fatalf("home dialed forward outpost with first byte 0x%02x, want 0x16 (TLS)", firstByte)
		}
		if got := protocol.Deref(row.Build); got != "older build" {
			t.Fatalf("outpost build = %q, want %q", got, "older build")
		}
		if got := protocol.Deref(row.LastError); !strings.Contains(got, "choose Update") {
			t.Fatalf("outpost last_error = %q, want it to say to choose Update", got)
		}
	})

	t.Run("reverse-outpost-dial-writes-transport-and-home-uses-rust", func(t *testing.T) {
		proxySock := filepath.Join(t.TempDir(), "reverse-proxy.sock")
		listener, err := net.Listen("unix", proxySock)
		if err != nil {
			t.Fatal(err)
		}
		testBinary, err := os.Executable()
		if err != nil {
			t.Fatal(err)
		}
		proxy := sshEnv.RouteScripted("reverse-home-proxy")
		proxy.Command("attn", "[ \"$1\" = _reverse-bridge ] && ATTN_TESTWORLD_SSH=pipe ATTN_TESTWORLD_PIPE='"+proxySock+"' exec '"+testBinary+"'\nexit 1")

		type observedDial struct {
			header    string
			firstByte byte
		}
		observed := make(chan observedDial, 1)
		done := make(chan struct{})
		go func() {
			defer close(done)
			for {
				client, err := listener.Accept()
				if err != nil {
					return
				}
				go func(c net.Conn) {
					defer c.Close()
					reader := bufio.NewReader(c)
					line, err := reader.ReadBytes('\n')
					if err != nil {
						return
					}
					upstream, err := net.Dial("unix", filepath.Join(home.Dir, "reverse-bridge.sock"))
					if err != nil {
						return
					}
					defer upstream.Close()
					if _, err := upstream.Write(line); err != nil {
						return
					}
					first := &firstReadByteConn{Conn: upstream}
					copied := make(chan struct{})
					go func() {
						defer close(copied)
						_, _ = io.Copy(c, first)
						_ = c.Close()
					}()
					_, _ = io.Copy(upstream, reader)
					_ = upstream.Close()
					<-copied
					if first.seen {
						select {
						case observed <- observedDial{header: strings.TrimSpace(string(line)), firstByte: first.first}:
						default:
						}
					}
				}(client)
			}
		}()
		t.Cleanup(func() {
			_ = listener.Close()
			<-done
		})

		laptop := testworld.NewStack(t)
		sshEnv.Use(laptop.World)
		laptop.Start()
		requireStdout(t, laptop.Attn("enrollment", "join", "--name", "rev-real", "reverse-home-proxy"), "dial:       reverse-home-proxy (bridged)")
		laptop.Stop()

		got := <-observed
		var parsed struct {
			Join      string `json:"join"`
			Transport string `json:"transport"`
		}
		if err := json.Unmarshal([]byte(got.header), &parsed); err != nil {
			t.Fatalf("parse reverse header %q: %v", got.header, err)
		}
		if parsed.Transport == "" {
			t.Fatalf("dialHomeOnce reverseHeader = %s, want non-empty transport", got.header)
		}
		if got.firstByte != 0x16 {
			t.Fatalf("home answered dialHomeOnce with first byte 0x%02x, want 0x16 (TLS)", got.firstByte)
		}
	})

	t.Run("reverse-header-without-transport-lets-no-outpost-in", func(t *testing.T) {
		_, err := serveOlderReverseOutpost(t, home, build)
		if err == nil {
			t.Fatal("the home let an outpost in that speaks the bridge of an older build")
		}
	})

	t.Run("bridge-socket-answers-0x16", func(t *testing.T) {
		outpost := testworld.NewStack(t)
		sshEnv.Use(outpost.World)
		outpost.Start()

		conn, _, err := bridge.Dial(context.Background(), bridge.DialConfig{
			Conn: bridgeSocket(t, outpost),
			Self: bridge.Identity{Instance: "default", DaemonID: "d-33333333333333333333333333333333", HomeID: "h-33333333333333333333333333333333", Build: build},
		})
		if err != nil {
			t.Fatalf("Rust dial to bridge.sock: %v", err)
		}
		_ = conn.Close()
	})
}

// TestADaemonSpeaksSSHWithAnOlderBuild leaves with the SSH transport of internal/bridge. The Rust daemon has none.
func TestADaemonSpeaksSSHWithAnOlderBuild(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Start()
	build := testworld.AttnBuild(t)

	t.Run("dials-a-reverse-header-without-transport", func(t *testing.T) {
		observed, err := serveOlderReverseOutpost(t, s, build)
		if !observed.seen || observed.first != 'S' {
			t.Fatalf("home answered reverseHeader without transport using first byte 0x%02x (seen=%v), want 'S'", observed.first, observed.seen)
		}
		var refusal *bridge.Refusal
		if !errors.As(err, &refusal) || refusal.Reason != "build" || refusal.Peer == nil {
			t.Fatalf("ServeConn = %v, want build refusal carrying home peer identity", err)
		}
	})

	t.Run("answers-at-its-bridge-socket", func(t *testing.T) {
		older := build
		older.Version = "v0.18.0"
		_, _, err := bridge.Dial(context.Background(), bridge.DialConfig{
			Conn: bridgeSocket(t, s),
			Self: bridge.Identity{Instance: "default", DaemonID: "d-33333333333333333333333333333333", HomeID: "h-33333333333333333333333333333333", Build: older},
			SSH:  true,
		})
		var refusal *bridge.Refusal
		if !errors.As(err, &refusal) || refusal.Reason != "build" {
			t.Fatalf("SSH dial from older home to bridge.sock = %v, want build refusal", err)
		}
	})
}

func serveOlderReverseOutpost(t *testing.T, home *testworld.Stack, build bridge.Build) (*firstReadByteConn, error) {
	t.Helper()
	raw, err := net.Dial("unix", filepath.Join(home.Dir, "reverse-bridge.sock"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := raw.Write([]byte(`{"join":"rev-old","daemon_id":"d-22222222222222222222222222222222"}` + "\n")); err != nil {
		t.Fatal(err)
	}
	observed := &firstReadByteConn{Conn: raw}
	older := build
	older.Version = "v0.18.0"
	return observed, bridge.ServeConn(context.Background(), observed, bridge.ServerConfig{
		HostKeyPath: filepath.Join(t.TempDir(), "bridge_host_key"),
		Self: func() bridge.Identity {
			return bridge.Identity{Instance: "default", DaemonID: "d-22222222222222222222222222222222", Name: "rev-old", Build: older}
		},
	}, func(*bridge.Conn) {})
}
