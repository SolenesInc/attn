package supervise

import "golang.org/x/sys/unix"

// awaitUncollected waits until the child has exited and leaves it to be collected. On macOS waitid also returns for a child
// that is only stopped (golang.org/issue/19314). A child that has exited already is refused with ESRCH.
func awaitUncollected(pid int) {
	queue, err := unix.Kqueue()
	if err != nil {
		return
	}
	defer func() { _ = unix.Close(queue) }()
	var exit unix.Kevent_t
	unix.SetKevent(&exit, pid, unix.EVFILT_PROC, unix.EV_ADD|unix.EV_ONESHOT)
	exit.Fflags = unix.NOTE_EXIT
	watch := []unix.Kevent_t{exit}
	for {
		_, err := unix.Kevent(queue, watch, make([]unix.Kevent_t, 1), nil)
		if err != unix.EINTR {
			return
		}
	}
}
