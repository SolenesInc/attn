// Command daemonperf runs the attnd of before a change and the one of after it in turn on the same made-up home and prints one table of
// idle CPU and wake-ups, memory, latency, start time, size and threads. It builds neither daemon.
//
//	go run ./scripts/daemonperf -before attnd-before -after attnd-after -attn attn -pty-host attn-pty-host -out results
//	go run ./scripts/daemonperf -table results
package main

import (
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"
	"time"
)

type options struct {
	engines    []engine
	attn       string
	ptyHost    string
	work       string
	out        string
	homes      []string
	measures   []string
	idle       time.Duration
	light      time.Duration
	runs       int
	terminals  int
	concurrent bool
	size       homeSize
}

type engine struct{ name, attnd, protocol string }

func (e engine) identify() (engine, error) {
	out, err := exec.Command(e.attnd, "--build-info-json").Output()
	if err != nil {
		return e, fmt.Errorf("read the build of %s: %w", e.attnd, err)
	}
	var build struct {
		ProtocolVersion string `json:"protocolVersion"`
	}
	if err := json.Unmarshal(out, &build); err != nil {
		return e, fmt.Errorf("read the build of %s: %w", e.attnd, err)
	}
	e.protocol = build.ProtocolVersion
	return e, nil
}

const (
	emptyHome = "empty"
	largeHome = "large"
)

var measureOrder = []string{"size", "start", "latency", "idle", "memory"}

func main() {
	var (
		before     = flag.String("before", "", "the attnd from before the change")
		after      = flag.String("after", "", "the attnd from after the change")
		attn       = flag.String("attn", "", "the attn CLI that both daemons launch agents with")
		ptyHost    = flag.String("pty-host", "", "the attn-pty-host that both daemons hold terminals in")
		work       = flag.String("work", "", "scratch folder for the made-up homes (default: a new one in /tmp)")
		out        = flag.String("out", "daemonperf-results", "folder that receives results.jsonl and table.md")
		table      = flag.String("table", "", "print the table from this results folder and measure nothing")
		homes      = flag.String("homes", emptyHome+","+largeHome, "made-up homes to measure")
		measures   = flag.String("measures", strings.Join(measureOrder, ","), "what to measure")
		only       = flag.String("engines", "before,after", "which daemons to run")
		idle       = flag.Duration("idle-window", 10*time.Minute, "length of each idle window")
		light      = flag.Duration("light-use", time.Hour, "length of the light use that the memory measure watches")
		runs       = flag.Int("runs", 5, "rounds of the latency and start measures, each on a new daemon")
		terminals  = flag.Int("terminals", 20, "quiet terminals that stay open")
		concurrent = flag.Bool("concurrent", false, "run both daemons at once in the idle and memory measures, on an idle machine only")
		seeds      = flag.Int("seeds", 2000, "seeds in the large home")
		documents  = flag.Int("documents", 2000, "documents in the large home's document store")
		files      = flag.Int("notebook-files", 1000, "markdown files in the large home's Notebook")
		closed     = flag.Int("closed-sessions", 500, "closed sessions in the large home")
	)
	flag.Parse()
	if *table != "" {
		exitOn(printTable(*table))
		return
	}
	opts := options{
		out: *out, work: *work, homes: split(*homes), measures: split(*measures), idle: *idle, light: *light,
		runs: *runs, terminals: *terminals, concurrent: *concurrent,
		size: homeSize{Seeds: *seeds, Documents: *documents, NotebookFiles: *files, ClosedSessions: *closed},
	}
	for _, name := range split(*only) {
		path, ok := map[string]string{"before": *before, "after": *after}[name]
		if !ok {
			exitOn(fmt.Errorf("-engines names %q; it takes before and after", name))
		}
		if path == "" {
			exitOn(fmt.Errorf("-%s is required", name))
		}
		identified, err := engine{name: name, attnd: absolute(path)}.identify()
		exitOn(err)
		opts.engines = append(opts.engines, identified)
	}
	if *attn == "" || *ptyHost == "" {
		exitOn(errors.New("-attn and -pty-host are required"))
	}
	opts.attn, opts.ptyHost = absolute(*attn), absolute(*ptyHost)
	exitOn(run(opts))
}

func run(opts options) error {
	if opts.work == "" {
		work, err := os.MkdirTemp("/tmp", "dp")
		if err != nil {
			return err
		}
		defer os.RemoveAll(work)
		opts.work = work
		cleanUpWhenInterrupted(work)
	} else {
		cleanUpWhenInterrupted("")
	}
	opts.work = absolute(opts.work)
	if err := os.MkdirAll(opts.work, 0o700); err != nil {
		return err
	}
	if err := os.MkdirAll(opts.out, 0o755); err != nil {
		return err
	}
	results, err := openResults(opts.out)
	if err != nil {
		return err
	}
	defer results.close()
	if slices.Contains(opts.measures, "size") {
		if err := measureSize(opts, results); err != nil {
			return fmt.Errorf("size: %w", err)
		}
	}
	measures := map[string]func(options, string, *resultLog) error{
		"start": measureStart, "latency": measureLatency, "idle": measureIdle, "memory": measureMemory,
	}
	for _, name := range measureOrder {
		measure := measures[name]
		if measure == nil || !slices.Contains(opts.measures, name) {
			continue
		}
		for _, home := range opts.homes {
			fmt.Printf("%s measuring %s on the %s home\n", time.Now().Format(time.TimeOnly), name, home)
			if err := measure(opts, home, results); err != nil {
				return fmt.Errorf("%s on the %s home: %w", name, home, err)
			}
		}
	}
	return printTable(opts.out)
}

func cleanUpWhenInterrupted(ownWork string) {
	interrupted := make(chan os.Signal, 1)
	signal.Notify(interrupted, os.Interrupt, syscall.SIGTERM, syscall.SIGHUP)
	go func() {
		<-interrupted
		endOpenWorlds()
		if ownWork != "" {
			_ = os.RemoveAll(ownWork)
		}
		os.Exit(130)
	}()
}

func eachEngine(opts options, concurrent bool, measure func(engine) error) error {
	if !concurrent {
		for _, e := range opts.engines {
			if err := measure(e); err != nil {
				return fmt.Errorf("%s: %w", e.name, err)
			}
		}
		return nil
	}
	failures := make([]error, len(opts.engines))
	var group sync.WaitGroup
	for i, e := range opts.engines {
		group.Go(func() {
			if err := measure(e); err != nil {
				failures[i] = fmt.Errorf("%s: %w", e.name, err)
			}
		})
	}
	group.Wait()
	return errors.Join(failures...)
}

func split(list string) []string {
	return strings.FieldsFunc(list, func(r rune) bool { return r == ',' })
}

func absolute(path string) string {
	full, err := filepath.Abs(path)
	exitOn(err)
	return full
}

func exitOn(err error) {
	if err != nil {
		fmt.Fprintln(os.Stderr, "daemonperf:", err)
		os.Exit(1)
	}
}
