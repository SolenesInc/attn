package automation

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"time"
)

const (
	localTimeFile = "/etc/localtime"
	timeZoneFile  = "/etc/timezone"
	zoneInfoDir   = "zoneinfo/"
)

var errMachineTimeZoneUnknown = errors.New("this machine does not say which time zone it is in")

func MachineTimeZone() (string, error) {
	if name, set := os.LookupEnv("TZ"); set {
		name = strings.TrimPrefix(name, ":")
		if name == "" {
			return "UTC", nil
		}
		if target, err := os.Readlink(name); err == nil {
			name = target
		}
		if zone, err := knownTimeZone(zoneName(name)); err == nil {
			return zone, nil
		}
	}
	if target, err := os.Readlink(localTimeFile); err == nil {
		if zone, err := knownTimeZone(zoneName(target)); err == nil {
			return zone, nil
		}
	}
	if written, err := os.ReadFile(timeZoneFile); err == nil {
		return knownTimeZone(strings.TrimSpace(string(written)))
	}
	return "", errMachineTimeZoneUnknown
}

func zoneName(path string) string {
	if _, name, found := strings.Cut(path, zoneInfoDir); found {
		return name
	}
	return path
}

func knownTimeZone(name string) (string, error) {
	if name == "" || name == "Local" || filepath.IsAbs(name) {
		return "", errMachineTimeZoneUnknown
	}
	if _, err := time.LoadLocation(name); err != nil {
		return "", errMachineTimeZoneUnknown
	}
	return name, nil
}
