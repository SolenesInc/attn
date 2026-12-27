package daemonctl

import (
	"fmt"
	"os"
	"strconv"
	"syscall"
	"testing"
)

func TestStopHelperLockPID(t *testing.T) {
	pidPath := os.Getenv("ATTN_TEST_HOLD_PID_PATH")
	if pidPath == "" {
		return
	}
	f, err := os.OpenFile(pidPath, os.O_CREATE|os.O_RDWR, 0o600)
	if err != nil {
		os.Exit(2)
	}
	if err := syscall.Flock(int(f.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		os.Exit(3)
	}
	if err := f.Truncate(0); err != nil {
		os.Exit(4)
	}
	if _, err := f.WriteAt([]byte(strconv.Itoa(os.Getpid())), 0); err != nil {
		os.Exit(5)
	}
	fmt.Println("ready")
	select {}
}
