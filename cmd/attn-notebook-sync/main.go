// attn-notebook-sync holds the Notebook sync engine for the Rust daemon, which
// starts it with one end of a socket pair as file descriptor 0.
package main

import (
	"fmt"
	"net"
	"os"
)

func main() {
	control, err := inheritedControl()
	if err != nil {
		fmt.Fprintf(os.Stderr, "attn-notebook-sync is started by attnd: %v\n", err)
		os.Exit(2)
	}
	(&program{control: control, log: os.Stderr}).run()
}

func inheritedControl() (*net.UnixConn, error) {
	file := os.NewFile(0, "control")
	defer file.Close()
	conn, err := net.FileConn(file)
	if err != nil {
		return nil, err
	}
	control, ok := conn.(*net.UnixConn)
	if !ok {
		return nil, fmt.Errorf("file descriptor 0 is a %T", conn)
	}
	return control, nil
}
