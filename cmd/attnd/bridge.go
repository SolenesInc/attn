package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/daemonctl"
	"github.com/victorarias/attn/internal/outpostssh"
)

func runBridge() { relayOrExit("bridge.sock") }

func runReverseBridge() { relayOrExit("reverse-bridge.sock") }

func relayOrExit(socketName string) {
	if err := relayBridge(context.Background(), socketName); err != nil {
		fmt.Fprintln(os.Stderr, err)
		exit(1)
	}
}

func relayBridge(ctx context.Context, socketName string) error {
	if runtime.GOOS == "linux" {
		enabled, err := outpostssh.KillUserProcesses(ctx)
		if err != nil {
			return err
		}
		if enabled {
			return fmt.Errorf("logind KillUserProcesses is on; outpost agents would die when ssh disconnects; turn KillUserProcesses off before adding this outpost")
		}
	}
	binary, err := os.Executable()
	if err != nil {
		return err
	}
	detachFromSSHSession()
	if _, err = daemonctl.Ensure(ctx, binary); err != nil {
		return err
	}
	socket, err := net.DialUnix("unix", nil, &net.UnixAddr{Name: filepath.Join(config.DataDir(), socketName), Net: "unix"})
	if err != nil {
		return err
	}
	defer socket.Close()
	go func() { _, _ = io.Copy(socket, os.Stdin); _ = socket.CloseWrite() }()
	_, err = io.Copy(os.Stdout, socket)
	_ = socket.CloseRead()
	_ = os.Stdout.Close()
	if daemonClosedWithInputUnread := errors.Is(err, syscall.ECONNRESET); daemonClosedWithInputUnread {
		return nil
	}
	return err
}

func detachFromSSHSession() {
	for _, pair := range os.Environ() {
		if key, _, _ := strings.Cut(pair, "="); strings.HasPrefix(key, "SSH_") {
			_ = os.Unsetenv(key)
		}
	}
}
