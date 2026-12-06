//go:build linux

package machinevitals

import (
	"bufio"
	"bytes"
	"fmt"
	"os"
	"strconv"
	"strings"
)

func (thisMachine) cpu() (cpuTicks, error) {
	data, err := os.ReadFile("/proc/stat")
	if err != nil {
		return cpuTicks{}, err
	}
	line, _, _ := bytes.Cut(data, []byte("\n"))
	fields := strings.Fields(string(line))
	if len(fields) < 9 || fields[0] != "cpu" {
		return cpuTicks{}, fmt.Errorf("/proc/stat starts with %q, not the cpu line", line)
	}
	var t [8]uint64
	for i := range t {
		if t[i], err = strconv.ParseUint(fields[i+1], 10, 64); err != nil {
			return cpuTicks{}, fmt.Errorf("/proc/stat cpu field %d: %w", i+1, err)
		}
	}
	user, nice, system, idle, iowait, irq, softirq, steal := t[0], t[1], t[2], t[3], t[4], t[5], t[6], t[7]
	busy := user + nice + system + irq + softirq + steal
	return cpuTicks{busy: busy, total: busy + idle + iowait}, nil
}

func (thisMachine) system() (Vitals, error) {
	var v Vitals
	cores, err := countCores()
	if err != nil {
		return v, err
	}
	v.Capacity.Cores = cores
	mem, err := meminfo()
	if err != nil {
		return v, err
	}
	v.Capacity.Memory, v.MemoryAvailable = mem["MemTotal"], mem["MemAvailable"]
	if v.Load1, err = load1(); err != nil {
		return v, err
	}
	v.Pressure.CPU = psiSome("cpu")
	v.Pressure.Memory = psiSome("memory")
	v.Pressure.IO = psiSome("io")
	return v, nil
}

func countCores() (int, error) {
	data, err := os.ReadFile("/proc/stat")
	if err != nil {
		return 0, err
	}
	cores := 0
	for line := range bytes.Lines(data) {
		if len(line) > 3 && bytes.HasPrefix(line, []byte("cpu")) && line[3] >= '0' && line[3] <= '9' {
			cores++
		}
	}
	if cores == 0 {
		return 0, fmt.Errorf("/proc/stat lists no cpu")
	}
	return cores, nil
}

func meminfo() (map[string]uint64, error) {
	f, err := os.Open("/proc/meminfo")
	if err != nil {
		return nil, err
	}
	defer f.Close()
	out := map[string]uint64{}
	scanner := bufio.NewScanner(f)
	for scanner.Scan() {
		name, rest, ok := strings.Cut(scanner.Text(), ":")
		if !ok || (name != "MemTotal" && name != "MemAvailable") {
			continue
		}
		fields := strings.Fields(rest)
		if len(fields) == 0 {
			continue
		}
		kb, err := strconv.ParseUint(fields[0], 10, 64)
		if err != nil {
			return nil, fmt.Errorf("/proc/meminfo %s: %w", name, err)
		}
		out[name] = kb * 1024
	}
	if out["MemTotal"] == 0 {
		return nil, fmt.Errorf("/proc/meminfo has no MemTotal")
	}
	return out, scanner.Err()
}

func load1() (float64, error) {
	data, err := os.ReadFile("/proc/loadavg")
	if err != nil {
		return 0, err
	}
	first, _, _ := strings.Cut(string(data), " ")
	return strconv.ParseFloat(first, 64)
}

// psiSome reads "some avg10" from /proc/pressure/<resource>; nil when the kernel has no PSI.
func psiSome(resource string) *float64 {
	data, err := os.ReadFile("/proc/pressure/" + resource)
	if err != nil {
		return nil
	}
	for line := range strings.Lines(string(data)) {
		fields := strings.Fields(line)
		if len(fields) < 2 || fields[0] != "some" {
			continue
		}
		value, ok := strings.CutPrefix(fields[1], "avg10=")
		if !ok {
			return nil
		}
		parsed, err := strconv.ParseFloat(value, 64)
		if err != nil {
			return nil
		}
		return &parsed
	}
	return nil
}
