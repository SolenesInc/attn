package config

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
)

const (
	defaultWSPort        = "9849"
	devWSPort            = "29849"
	derivedPortBase      = 20000
	derivedPortSpan      = 9849
	instancePortFileName = "ws-port"
)

func WSPortForInstance(instance string) string {
	return instancePorts(DataDirForInstance("")).port(instance)
}

type instancePorts string

func (base instancePorts) port(instance string) string {
	name, fixed := fixedOrNamedInstance(instance)
	if fixed != "" {
		return fixed
	}
	if stored, ok := base.stored(name); ok {
		return stored
	}
	return derivedInstancePort(name)
}

func fixedOrNamedInstance(instance string) (name, fixedPort string) {
	p := strings.ToLower(strings.TrimSpace(instance))
	switch {
	case p == "" || p == "default" || !instanceNamePattern().MatchString(p):
		return "", defaultWSPort
	case p == "dev":
		return p, devWSPort
	default:
		return p, ""
	}
}

func derivedInstancePort(instance string) string {
	return strconv.Itoa(derivedPortBase + int(instanceFNV(instance)%derivedPortSpan))
}

func (base instancePorts) dir(name string) string {
	return string(base) + "-" + name
}

func (base instancePorts) stored(name string) (string, bool) {
	data, err := os.ReadFile(filepath.Join(base.dir(name), instancePortFileName))
	if err != nil {
		return "", false
	}
	port, err := strconv.Atoi(strings.TrimSpace(string(data)))
	if err != nil || port < 1 || port > 65535 {
		return "", false
	}
	return strconv.Itoa(port), true
}
