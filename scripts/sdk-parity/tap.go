package main

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strconv"
	"sync"
	"syscall"
	"time"
)

type tapConfig struct {
	CLI string `json:"cli"`
	Out string `json:"out"`
}

type rawSpawn struct {
	Argv    []string `json:"argv"`
	Env     []string `json:"env"`
	Cwd     string   `json:"cwd"`
	StartUS int64    `json:"start_unix_micro"`
	PGID    int      `json:"pgid"`
}

type tapEvent struct {
	T      float64         `json:"t"`
	Dir    string          `json:"dir"`
	Line   json.RawMessage `json:"line,omitempty"`
	Raw    *string         `json:"raw,omitempty"`
	Signal string          `json:"signal,omitempty"`
	Code   *int            `json:"code,omitempty"`
}

type tapRecorder struct {
	mu    sync.Mutex
	start time.Time
	out   *os.File
}

func (r *tapRecorder) record(e tapEvent) {
	r.mu.Lock()
	defer r.mu.Unlock()
	e.T = float64(time.Since(r.start).Microseconds()) / 1000
	encoded, _ := json.Marshal(e)
	_, _ = r.out.Write(append(encoded, '\n'))
}

func (r *tapRecorder) line(dir string, text []byte) {
	e := tapEvent{Dir: dir}
	if json.Valid(text) {
		e.Line = append(json.RawMessage(nil), text...)
	} else {
		raw := string(text)
		e.Raw = &raw
	}
	r.record(e)
}

func tap(args []string) int {
	start := time.Now()
	config, err := readTapConfig()
	if err != nil {
		fmt.Fprintln(os.Stderr, "sdk-parity tap:", err)
		return 2
	}
	dir, lock, err := claimTapDir(config.Out)
	if err != nil {
		fmt.Fprintln(os.Stderr, "sdk-parity tap:", err)
		return 2
	}
	defer lock.Close()
	code, err := runTapped(config, dir, args, start)
	if err != nil {
		fmt.Fprintln(os.Stderr, "sdk-parity tap:", err)
		return 2
	}
	return code
}

func readTapConfig() (tapConfig, error) {
	data, err := os.ReadFile(filepath.Join(filepath.Dir(os.Args[0]), "tap.json"))
	if err != nil {
		return tapConfig{}, err
	}
	var c tapConfig
	return c, json.Unmarshal(data, &c)
}

func claimTapDir(out string) (string, *os.File, error) {
	for n := 0; ; n++ {
		dir := filepath.Join(out, strconv.Itoa(n))
		lock, err := os.OpenFile(dir+".lock", os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o644)
		if errors.Is(err, os.ErrExist) {
			continue
		}
		if err != nil {
			return "", nil, err
		}
		if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
			lock.Close()
			return "", nil, err
		}
		return dir, lock, os.Mkdir(dir, 0o755)
	}
}

func runTapped(config tapConfig, dir string, args []string, start time.Time) (int, error) {
	cwd, _ := os.Getwd()
	wire, err := os.Create(filepath.Join(dir, "wire.jsonl"))
	if err != nil {
		return 0, err
	}
	defer wire.Close()
	stderrLog, err := os.Create(filepath.Join(dir, "stderr.log"))
	if err != nil {
		return 0, err
	}
	defer stderrLog.Close()
	rec := &tapRecorder{start: start, out: wire}

	cmd := exec.Command(config.CLI, args...)
	cmd.Env = os.Environ()
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	cmd.Stderr = io.MultiWriter(os.Stderr, stderrLog)
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return 0, err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return 0, err
	}
	signal.Ignore(syscall.SIGPIPE)
	signals := make(chan os.Signal, 8)
	signal.Notify(signals, syscall.SIGTERM, syscall.SIGINT, syscall.SIGHUP)
	if err := cmd.Start(); err != nil {
		return 0, err
	}
	spawn := rawSpawn{Argv: os.Args, Env: os.Environ(), Cwd: cwd, StartUS: start.UnixMicro(), PGID: cmd.Process.Pid}
	if err := writeJSON(filepath.Join(dir, "spawn.json"), spawn); err != nil {
		return 0, err
	}
	if err := os.WriteFile(filepath.Join(dir, "pids"), []byte(strconv.Itoa(cmd.Process.Pid)+"\n"), 0o644); err != nil {
		return 0, err
	}
	go func() {
		for sig := range signals {
			rec.record(tapEvent{Dir: "signal", Signal: signalName(sig)})
			_ = cmd.Process.Signal(sig)
		}
	}()
	go func() {
		copyLines(os.Stdin, stdin, func(line []byte) { rec.line("in", line) })
		rec.record(tapEvent{Dir: "stdin_end"})
		stdin.Close()
	}()
	copyLines(stdout, os.Stdout, func(line []byte) { rec.line("out", line) })
	err = cmd.Wait()
	exit := tapEvent{Dir: "exit"}
	var status syscall.WaitStatus
	if cmd.ProcessState != nil {
		status, _ = cmd.ProcessState.Sys().(syscall.WaitStatus)
	}
	if status.Signaled() {
		exit.Signal = signalName(status.Signal())
	} else {
		code := cmd.ProcessState.ExitCode()
		exit.Code = &code
	}
	rec.record(exit)
	if status.Signaled() {
		signal.Reset(status.Signal())
		_ = syscall.Kill(os.Getpid(), status.Signal())
	}
	var exitErr *exec.ExitError
	if err != nil && !errors.As(err, &exitErr) {
		return 0, err
	}
	return cmd.ProcessState.ExitCode(), nil
}

func copyLines(from io.Reader, to io.Writer, seen func([]byte)) {
	reader := bufio.NewReaderSize(from, 1<<20)
	for {
		line, err := reader.ReadBytes('\n')
		if len(line) > 0 {
			text := line
			if text[len(text)-1] == '\n' {
				text = text[:len(text)-1]
			}
			seen(text)
			_, _ = to.Write(line)
		}
		if err != nil {
			return
		}
	}
}

func signalName(sig os.Signal) string {
	if s, ok := sig.(syscall.Signal); ok {
		switch s {
		case syscall.SIGTERM:
			return "SIGTERM"
		case syscall.SIGINT:
			return "SIGINT"
		case syscall.SIGHUP:
			return "SIGHUP"
		case syscall.SIGKILL:
			return "SIGKILL"
		}
	}
	return sig.String()
}

func writeJSON(path string, v any) error {
	encoded, err := json.MarshalIndent(v, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(path, append(encoded, '\n'), 0o644)
}

func observeCommand(args []string) error {
	if len(args) != 2 {
		return errors.New("usage: sdk-parity observe <wire.jsonl> <start-unix-micro>")
	}
	startUS, err := strconv.ParseInt(args[1], 10, 64)
	if err != nil {
		return err
	}
	_, _ = io.Copy(io.Discard, os.Stdin)
	wire, err := os.OpenFile(args[0], os.O_APPEND|os.O_WRONLY, 0)
	if err != nil {
		return err
	}
	defer wire.Close()
	encoded, _ := json.Marshal(tapEvent{T: float64(time.Now().UnixMicro()-startUS) / 1000, Dir: "death"})
	_, err = wire.Write(append(encoded, '\n'))
	return err
}
