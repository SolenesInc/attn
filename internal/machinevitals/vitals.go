package machinevitals

import (
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

type Capacity struct {
	Cores  int
	Memory uint64
	OS     string
	Arch   string
}

type Pressure struct {
	CPU, Memory, IO *float64
	MemoryLevel     MemoryLevel
}

type MemoryLevel string

type Disk struct {
	Path        string
	Folders     []string
	Free, Total uint64
}

type Vitals struct {
	Capacity        Capacity
	BusyCores       float64
	Window          time.Duration
	Load1           float64
	MemoryAvailable uint64
	Pressure        Pressure
	Disks           []Disk
}

// EnvVitals holds, as JSON, the Vitals of a machine that a daemon reads in place of the one it runs on, so a test
// decides the health of its machines whatever the load of the computer running it.
const EnvVitals = "ATTN_TEST_MACHINE_VITALS"

const WindowTimer stepclock.Name = "machine-vitals-window"
