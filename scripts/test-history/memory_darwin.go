package main

import "golang.org/x/sys/unix"

func memoryBytes() uint64 {
	bytes, err := unix.SysctlUint64("hw.memsize")
	if err != nil {
		return 0
	}
	return bytes
}

func availableMemoryBytes() uint64 {
	percent, err := unix.SysctlUint32("kern.memorystatus_level")
	if err != nil {
		return 0
	}
	return memoryBytes() / 100 * uint64(percent)
}
