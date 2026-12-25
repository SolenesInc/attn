package supervise

import "golang.org/x/sys/unix"

// awaitUncollected waits until the child has exited and leaves it to be collected.
func awaitUncollected(pid int) {
	for unix.Waitid(unix.P_PID, pid, nil, unix.WEXITED|unix.WNOWAIT, nil) == unix.EINTR {
	}
}
