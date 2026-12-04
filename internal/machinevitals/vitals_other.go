//go:build !linux && !(darwin && cgo)

package machinevitals

import "errors"

var errUnsupported = errors.New("machine vitals are read on Linux and macOS only")

func readCPU() (cpuTicks, error) { return cpuTicks{}, errUnsupported }

func readSystem() (Vitals, error) { return Vitals{}, errUnsupported }
