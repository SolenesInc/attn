package switchpractice

import (
	"fmt"
	"os"
	"os/exec"
	"os/user"
	"strings"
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
	return os.Readlink(fmt.Sprintf("/proc/%d/exe", pid))
}

// sandboxed gives the program a root of its own with the system's libraries and the folder in it, and nothing to run.
func sandboxed(folder, program string, env []string) *exec.Cmd {
	args := []string{"--unshare-all", "--die-with-parent", "--clearenv", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"}
	for _, path := range []string{"/lib64", "/usr/lib64", "/lib/x86_64-linux-gnu", "/usr/lib/x86_64-linux-gnu", "/etc/passwd", "/etc/localtime",
		"/etc/ssl/certs", "/etc/pki/ca-trust/extracted", "/etc/pki/tls/certs", "/etc/pki/tls/cert.pem"} {
		if at, err := os.Readlink(path); err == nil && !strings.HasPrefix(path, "/etc/") {
			args = append(args, "--symlink", at, path)
			continue
		}
		args = append(args, "--ro-bind-try", path, path)
	}
	args = append(args, "--bind", folder, folder, "--remount-ro", "/")
	for _, set := range env {
		name, value, _ := strings.Cut(set, "=")
		args = append(args, "--setenv", name, value)
	}
	return exec.Command("bwrap", append(args, "--", program, "inside")...)
}
