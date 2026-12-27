package main

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"math"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
)

type result struct {
	Measure string    `json:"measure"`
	Home    string    `json:"home"`
	Engine  string    `json:"engine"`
	Metric  string    `json:"metric"`
	Unit    string    `json:"unit"`
	Samples []float64 `json:"samples"`
}

type resultLog struct {
	mu   sync.Mutex
	file *os.File
}

const resultsFile = "results.jsonl"

func openResults(dir string) (*resultLog, error) {
	file, err := os.OpenFile(filepath.Join(dir, resultsFile), os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o644)
	return &resultLog{file: file}, err
}

func (l *resultLog) close() { _ = l.file.Close() }

func (l *resultLog) add(r result) error {
	line, err := json.Marshal(r)
	if err != nil {
		return err
	}
	l.mu.Lock()
	defer l.mu.Unlock()
	_, err = l.file.Write(append(line, '\n'))
	return err
}

type series struct {
	log     *resultLog
	measure string
	home    string
	engine  string
	order   []string
	units   map[string]string
	samples map[string][]float64
}

func newSeries(log *resultLog, measure, home, engine string) *series {
	return &series{log: log, measure: measure, home: home, engine: engine, units: map[string]string{}, samples: map[string][]float64{}}
}

func (s *series) add(metric, unit string, value float64) {
	if _, known := s.units[metric]; !known {
		s.order, s.units[metric] = append(s.order, metric), unit
	}
	s.samples[metric] = append(s.samples[metric], value)
}

func (s *series) save() error {
	var failures []error
	for _, metric := range s.order {
		failures = append(failures, s.log.add(result{s.measure, s.home, s.engine, metric, s.units[metric], s.samples[metric]}))
	}
	return errors.Join(failures...)
}

func median(values []float64) float64 {
	sorted := slices.Sorted(slices.Values(values))
	middle := len(sorted) / 2
	if len(sorted)%2 == 1 {
		return sorted[middle]
	}
	return (sorted[middle-1] + sorted[middle]) / 2
}

func mean(values []float64) float64 {
	var total float64
	for _, value := range values {
		total += value
	}
	return total / float64(len(values))
}

func center(measure string) func([]float64) float64 {
	if measure == "idle" {
		return mean
	}
	return median
}

func percentile(values []float64, p float64) float64 {
	sorted := slices.Sorted(slices.Values(values))
	return sorted[int(math.Ceil(p*float64(len(sorted))))-1]
}

type row struct{ measure, home, metric, unit string }

func printTable(dir string) error {
	file, err := os.Open(filepath.Join(dir, resultsFile))
	if errors.Is(err, fs.ErrNotExist) {
		return fmt.Errorf("%s holds no %s", dir, resultsFile)
	}
	if err != nil {
		return err
	}
	defer file.Close()
	cells := map[row]map[string][]float64{}
	var rows []row
	lines := bufio.NewScanner(file)
	lines.Buffer(nil, 16<<20)
	for lines.Scan() {
		var r result
		if err := json.Unmarshal(lines.Bytes(), &r); err != nil {
			return err
		}
		key := row{r.Measure, r.Home, r.Metric, r.Unit}
		if cells[key] == nil {
			cells[key], rows = map[string][]float64{}, append(rows, key)
		}
		cells[key][r.Engine] = r.Samples
	}
	if err := lines.Err(); err != nil {
		return err
	}
	slices.SortStableFunc(rows, func(a, b row) int {
		if by := slices.Index(measureOrder, a.measure) - slices.Index(measureOrder, b.measure); by != 0 {
			return by
		}
		return strings.Compare(a.home, b.home)
	})
	out := []string{"| Measure | Home | What | Before | After | After / before | Verdict |", "|---|---|---|---|---|---|---|"}
	for _, key := range rows {
		beforeSamples, afterSamples := cells[key]["before"], cells[key]["after"]
		typical := center(key.measure)
		ratio, verdict := "", ""
		if len(beforeSamples) > 0 && len(afterSamples) > 0 {
			if typical(beforeSamples) > 0 {
				ratio = strconv.FormatFloat(typical(afterSamples)/typical(beforeSamples), 'f', 2, 64)
			}
			verdict = judge(key.measure, beforeSamples, afterSamples)
		}
		out = append(out, fmt.Sprintf("| %s | %s | %s (%s) | %s | %s | %s | %s |", key.measure, key.home, key.metric, key.unit, shown(typical, beforeSamples), shown(typical, afterSamples), ratio, verdict))
	}
	table := strings.Join(out, "\n") + "\n"
	fmt.Print(table)
	return os.WriteFile(filepath.Join(dir, "table.md"), []byte(table), 0o644)
}

func judge(measure string, beforeSamples, afterSamples []float64) string {
	typical := center(measure)
	apart := typical(afterSamples) - typical(beforeSamples)
	switch {
	case math.Abs(apart) <= math.Abs(typical(beforeSamples))/100:
		return "same"
	case measure != "size" && min(len(beforeSamples), len(afterSamples)) < 2:
		return "one sample"
	case measure == "idle":
		if math.Abs(apart) <= 2*math.Hypot(standardError(beforeSamples), standardError(afterSamples)) {
			return "within spread"
		}
	case slices.Min(afterSamples) <= slices.Max(beforeSamples) && slices.Max(afterSamples) >= slices.Min(beforeSamples):
		return "within spread"
	}
	if apart > 0 {
		return "**worse**"
	}
	return "better"
}

func standardError(values []float64) float64 {
	var squares float64
	for _, value := range values {
		squares += (value - mean(values)) * (value - mean(values))
	}
	return math.Sqrt(squares / float64(len(values)*(len(values)-1)))
}

func shown(typical func([]float64) float64, samples []float64) string {
	if len(samples) == 0 {
		return "-"
	}
	number := func(v float64) string {
		digits := 2
		switch {
		case math.Abs(v) >= 100:
			digits = 0
		case math.Abs(v) >= 10:
			digits = 1
		}
		return strconv.FormatFloat(v, 'f', digits, 64)
	}
	if len(samples) == 1 {
		return number(samples[0])
	}
	return fmt.Sprintf("%s (%s to %s, n=%d)", number(typical(samples)), number(slices.Min(samples)), number(slices.Max(samples)), len(samples))
}
