//go:build !linux && !(darwin && cgo)

package machinevitals

func readProcessPaths() ([]ProcessPaths, error) { return nil, errUnsupported }
