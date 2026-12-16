package machinevitals

type ProcessPaths struct {
	PID   int
	Name  string
	Paths []string
}

// ReadProcessPaths lists the working directory and open files of every process of this machine's own user. Another
// user's process cannot be read, so it is left out.
// Receipt (s-gapd6w, 2026-12-16): on the Mac, 5 passes read 825 processes and about 12,000 paths in 81-135 ms of
// CPU each, where lsof needs 10.5-10.9 s for the same open files.
func ReadProcessPaths() ([]ProcessPaths, error) { return readProcessPaths() }

func ReadProcessCommand(pid int) ([]string, error) { return readProcessCommand(pid) }
