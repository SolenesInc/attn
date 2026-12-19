//go:build !linux

package main

import (
	"errors"
	"os/exec"
)

// offline runs self with args as it is: only Linux gives an unprivileged process a network namespace, so elsewhere
// the refusing proxy alone keeps the CLI off the network.
func offline(self string, args ...string) *exec.Cmd {
	return exec.Command(self, args...)
}

func loopbackOnly([]string) error {
	return errors.New(loopbackOnlyCommand + " runs only on Linux")
}
