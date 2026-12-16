//go:build linux

package machinevitals

import (
	"os"
	"strconv"
	"strings"
	"syscall"
)

func readProcessPaths() ([]ProcessPaths, error) {
	names, err := readDirNames("/proc")
	if err != nil {
		return nil, err
	}
	uid := os.Getuid()
	var out []ProcessPaths
	for _, name := range names {
		pid, err := strconv.Atoi(name)
		if err != nil {
			continue
		}
		dir := "/proc/" + name
		var owner syscall.Stat_t
		if syscall.Stat(dir, &owner) != nil || int(owner.Uid) != uid {
			continue
		}
		comm, _ := os.ReadFile(dir + "/comm")
		entry := ProcessPaths{PID: pid, Name: strings.TrimSpace(string(comm))}
		if cwd, err := os.Readlink(dir + "/cwd"); err == nil {
			entry.Paths = append(entry.Paths, cwd)
		}
		fds, _ := readDirNames(dir + "/fd")
		for _, fd := range fds {
			if target, err := os.Readlink(dir + "/fd/" + fd); err == nil && strings.HasPrefix(target, "/") {
				entry.Paths = append(entry.Paths, target)
			}
		}
		out = append(out, entry)
	}
	return out, nil
}

func readDirNames(path string) ([]string, error) {
	dir, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer dir.Close()
	return dir.Readdirnames(-1)
}
