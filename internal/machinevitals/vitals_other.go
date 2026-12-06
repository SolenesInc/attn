//go:build !linux && !(darwin && cgo)

package machinevitals

import "errors"

var errUnsupported = errors.New("machine vitals are read on Linux and macOS only")

func (thisMachine) cpu() (cpuTicks, error) { return cpuTicks{}, errUnsupported }

func (thisMachine) system() (Vitals, error) { return Vitals{}, errUnsupported }
