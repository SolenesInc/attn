//go:build !linux && !(darwin && cgo)

package machinevitals

func readCPU() (cpuTicks, error) { return cpuTicks{}, errUnsupported }

func readSystem() (Vitals, error) { return Vitals{}, errUnsupported }
