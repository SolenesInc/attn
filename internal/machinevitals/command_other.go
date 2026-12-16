//go:build !linux && !darwin

package machinevitals

func readProcessCommand(int) ([]string, error) { return nil, errUnsupported }
