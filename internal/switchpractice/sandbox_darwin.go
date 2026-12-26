package switchpractice

import (
	"bytes"
	"fmt"
	"os/exec"
	"os/user"

	"golang.org/x/sys/unix"
)

func accountHome() (string, error) {
	account, err := user.Current()
	if err != nil {
		return "", err
	}
	return account.HomeDir, nil
}

// ProgramOf names the file that a process runs.
func ProgramOf(pid int) (string, error) {
	args, err := unix.SysctlRaw("kern.procargs2", pid)
	if err != nil || len(args) < 4 {
		return "", fmt.Errorf("read the program of the daemon: %w", err)
	}
	path, _, _ := bytes.Cut(args[4:], []byte{0})
	return string(path), nil
}

// sandboxed keeps the program to files and programs in the folder and to the practice's own port and sockets. It may read
// the names in the account's home, because the Rust daemon looks there for the folders that it must not open.
func sandboxed(folder, program string, env []string) *exec.Cmd {
	home, _ := accountHome()
	rules := fmt.Sprintf(`(version 1)
(deny default)
(import "system.sb")
(deny network*)
(deny process-exec*)
(deny mach-lookup (global-name "com.apple.SecurityServer") (global-name "com.apple.securityd.xpc"))
(allow process-fork)
(allow signal (target same-sandbox))
(allow sysctl-read)
(allow file-read-metadata)
(allow file-read-data (literal %[4]q))
(allow file-read* file-write* (subpath %[1]q))
(allow process-exec (subpath %[2]q))
(allow network* (subpath %[1]q))
(allow network-bind network-inbound (local ip "localhost:%[3]s"))
(allow network-outbound (remote ip "localhost:%[3]s"))`, folder, folder+"/programs", port, home)
	run := exec.Command("/usr/bin/sandbox-exec", "-p", rules, program, "inside")
	run.Env = env
	return run
}
