// Package fakeptyhost is the PTY host program that Wire tests start in place of attn-pty-host. It runs no terminal: it
// takes the host's place on the socket the daemon names and relays every connection to the test that named
// ATTN_FAKE_PTY_SOCK, which answers the PTY host protocol itself.
package fakeptyhost

import (
	"bufio"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/ptyhost"
)

const SocketVar = "ATTN_FAKE_PTY_SOCK"

type Kind string

const (
	KindLifeline Kind = "lifeline"
	KindConn     Kind = "conn"
)

// Host is how the daemon started this host, as attn-pty-host's arguments name it.
type Host struct {
	PID              int    `json:"pid"`
	DaemonInstanceID string `json:"daemon_instance_id"`
	Generation       string `json:"generation"`
	SocketPath       string `json:"socket_path"`
	RegistryDir      string `json:"registry_dir"`
	RegistryPath     string `json:"host_registry_path"`
	ControlToken     string `json:"control_token"`
}

// Header opens each connection to the test: the host's lifeline first, then one per daemon connection, after which the
// bytes are the daemon's own. DaemonPID is the process at the daemon's end of a connection, as its socket names it.
type Header struct {
	Kind      Kind `json:"kind"`
	Host      Host `json:"host"`
	DaemonPID int  `json:"daemon_pid,omitempty"`
}

// Welcome is the test's answer to the lifeline, before the host announces itself in its registry.
type Welcome struct {
	SnapshotFormat string `json:"snapshot_format"`
}

func Main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "fake PTY host:", err)
		os.Exit(1)
	}
}

func run() error {
	host, err := parseHost(os.Args[1:])
	if err != nil {
		return err
	}
	control := os.Getenv(SocketVar)
	if control == "" {
		return errors.New(SocketVar + " is unset: only a Wire test that serves fake terminals starts this host")
	}
	lifeline, welcome, err := dialLifeline(control, host)
	if err != nil {
		return err
	}
	listener, err := net.Listen("unix", host.SocketPath)
	if err != nil {
		return err
	}
	if err := writeRegistry(host, welcome); err != nil {
		return err
	}
	var relays sync.WaitGroup
	relays.Add(1)
	go relayEach(listener, control, host, &relays)
	_, _ = io.Copy(io.Discard, lifeline)
	_ = os.Remove(host.RegistryPath)
	_ = listener.Close()
	relays.Wait()
	return nil
}

func parseHost(args []string) (Host, error) {
	host := Host{PID: os.Getpid()}
	flags := flag.NewFlagSet("fakeptyhost", flag.ContinueOnError)
	flags.StringVar(&host.DaemonInstanceID, "daemon-instance-id", "", "")
	flags.StringVar(&host.Generation, "generation", "", "")
	flags.StringVar(&host.SocketPath, "socket-path", "", "")
	flags.StringVar(&host.RegistryDir, "registry-dir", "", "")
	flags.StringVar(&host.RegistryPath, "host-registry-path", "", "")
	flags.StringVar(&host.ControlToken, "control-token", "", "")
	flags.Int64("idle-timeout-ms", 0, "")
	if err := flags.Parse(args); err != nil {
		return Host{}, err
	}
	if host.SocketPath == "" || host.RegistryPath == "" || host.RegistryDir == "" || host.ControlToken == "" {
		return Host{}, fmt.Errorf("started without the arguments attn-pty-host takes: %q", args)
	}
	return host, nil
}

func dialLifeline(control string, host Host) (net.Conn, Welcome, error) {
	conn, err := dialTest(control, Header{Kind: KindLifeline, Host: host})
	if err != nil {
		return nil, Welcome{}, err
	}
	var welcome Welcome
	line, err := bufio.NewReader(conn).ReadBytes('\n')
	if err == nil {
		err = json.Unmarshal(line, &welcome)
	}
	if err != nil {
		_ = conn.Close()
		return nil, Welcome{}, fmt.Errorf("the test did not welcome the host: %w", err)
	}
	return conn, welcome, nil
}

func dialTest(control string, header Header) (net.Conn, error) {
	conn, err := net.Dial("unix", control)
	if err != nil {
		return nil, err
	}
	if err := json.NewEncoder(conn).Encode(header); err != nil {
		_ = conn.Close()
		return nil, err
	}
	return conn, nil
}

func writeRegistry(host Host, welcome Welcome) error {
	executable, _ := os.Executable()
	entry := ptyhost.HostRegistry{
		Version: 1, DaemonInstanceID: host.DaemonInstanceID, HostPID: host.PID, SocketPath: host.SocketPath,
		ControlToken: host.ControlToken, Executable: executable, StartedAt: time.Now().UTC().Format(time.RFC3339),
		SnapshotFormat: welcome.SnapshotFormat, ArtifactID: host.Generation,
	}
	data, err := json.Marshal(entry)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(host.RegistryPath), 0o700); err != nil {
		return err
	}
	staged := host.RegistryPath + ".tmp"
	if err := os.WriteFile(staged, data, 0o600); err != nil {
		return err
	}
	return os.Rename(staged, host.RegistryPath)
}

func relayEach(listener net.Listener, control string, host Host, relays *sync.WaitGroup) {
	defer relays.Done()
	for {
		daemon, err := listener.Accept()
		if err != nil {
			return
		}
		relays.Add(1)
		go relay(daemon, control, host, relays)
	}
}

func relay(daemon net.Conn, control string, host Host, relays *sync.WaitGroup) {
	defer relays.Done()
	defer daemon.Close()
	test, err := dialTest(control, Header{Kind: KindConn, Host: host, DaemonPID: peerPID(daemon)})
	if err != nil {
		return
	}
	defer test.Close()
	done := make(chan struct{}, 2)
	go func() { _, _ = io.Copy(test, daemon); done <- struct{}{} }()
	go func() { _, _ = io.Copy(daemon, test); done <- struct{}{} }()
	<-done
}
