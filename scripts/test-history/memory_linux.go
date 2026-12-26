package main

import (
	"os"
	"regexp"
	"strconv"

	"golang.org/x/sys/unix"
)

var memAvailable = regexp.MustCompile(`(?m)^MemAvailable:\s+(\d+) kB$`)

func memoryBytes() uint64 {
	var info unix.Sysinfo_t
	if unix.Sysinfo(&info) != nil {
		return 0
	}
	return uint64(info.Totalram) * uint64(info.Unit)
}

func availableMemoryBytes() uint64 {
	meminfo, _ := os.ReadFile("/proc/meminfo")
	match := memAvailable.FindSubmatch(meminfo)
	if match == nil {
		return 0
	}
	kilobytes, _ := strconv.ParseUint(string(match[1]), 10, 64)
	return kilobytes << 10
}
