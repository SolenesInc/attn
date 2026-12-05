//go:build !linux && !(darwin && cgo)

package machinevitals

import "time"

func readProcesses() ([]sample, error) { return nil, errUnsupported }

func startedAt(int) (time.Time, error) { return time.Time{}, errUnsupported }
