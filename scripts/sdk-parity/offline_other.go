//go:build !linux

package main

import (
	"context"
	"errors"
	"os/exec"
)

// offline runs self with args as it is: only Linux gives an unprivileged process a network namespace, so elsewhere
// the refusing proxy alone keeps the CLI off the network.
func offline(ctx context.Context, self string, args ...string) *exec.Cmd {
	return exec.CommandContext(ctx, self, args...)
}

func loopbackOnly([]string) error {
	return errors.New(loopbackOnlyCommand + " runs only on Linux")
}
