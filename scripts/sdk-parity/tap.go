package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strconv"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

type tapConfig struct {
	CLI      string       `json:"cli"`
	Out      string       `json:"out"`
	Accounts *accountsTap `json:"accounts,omitempty"`
}

func tap(args []string) int {
	start := time.Now()
	config, err := readTapConfig()
	if err != nil {
		fmt.Fprintln(os.Stderr, "sdk-parity tap:", err)
		return 2
	}
	log, err := sdkparity.ClaimProcessLog(config.Out, start)
	if err != nil {
		fmt.Fprintln(os.Stderr, "sdk-parity tap:", err)
		return 2
	}
	defer log.Close()
	code, err := runTapped(config, log, args)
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

func runTapped(config tapConfig, log *sdkparity.ProcessLog, args []string) (int, error) {
	cwd, _ := os.Getwd()
	stderrLog, err := os.Create(filepath.Join(log.Dir, "stderr.log"))
	if err != nil {
		return 0, err
	}
	defer stderrLog.Close()

	cmd := exec.Command(config.CLI, args...)
	cmd.Env = os.Environ()
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	stderr, err := cmd.StderrPipe()
	if err != nil {
		return 0, err
	}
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
	if err := log.Spawned(sdkparity.ProcessSpawn{Argv: os.Args, Env: os.Environ(), Cwd: cwd, PGID: cmd.Process.Pid}); err != nil {
		return 0, err
	}
	if err := os.WriteFile(filepath.Join(log.Dir, "pids"), []byte(strconv.Itoa(cmd.Process.Pid)+"\n"), 0o644); err != nil {
		return 0, err
	}
	go func() {
		for sig := range signals {
			log.RecordSignal(os.Stdin, sig.(syscall.Signal))
			_ = cmd.Process.Signal(sig)
		}
	}()
	gate := newAccountGate(config.Accounts, cmd.Process.Pid, log, config.Out)
	go func() {
		if gate == nil {
			copyLines(os.Stdin, stdin, recordLine(log, sdkparity.DirIn))
		} else {
			gate.copyStdin(os.Stdin, stdin, recordLine(log, sdkparity.DirIn))
		}
		log.Record(sdkparity.WireEvent{Dir: sdkparity.DirStdinEnd})
		stdin.Close()
	}()
	stderrDone := make(chan struct{})
	go func() {
		copyLines(stderr, io.MultiWriter(os.Stderr, stderrLog), func(line []byte, _ bool) { log.Record(sdkparity.StderrEvent(line)) })
		close(stderrDone)
	}()
	recordOut := recordLine(log, sdkparity.DirOut)
	if gate == nil {
		copyLines(stdout, os.Stdout, recordOut)
	} else {
		copyLines(stdout, os.Stdout, func(line []byte, terminated bool) {
			recordOut(line, terminated)
			gate.sawStdout(line)
		})
		gate.stdoutEnded()
	}
	<-stderrDone
	err = cmd.Wait()
	exit := sdkparity.WireEvent{Dir: sdkparity.DirExit}
	var status syscall.WaitStatus
	if cmd.ProcessState != nil {
		status, _ = cmd.ProcessState.Sys().(syscall.WaitStatus)
	}
	if status.Signaled() {
		exit.Signal = sdkparity.SignalName(status.Signal())
	} else {
		code := cmd.ProcessState.ExitCode()
		exit.Code = &code
	}
	log.Record(exit)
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

func recordLine(log *sdkparity.ProcessLog, dir string) func([]byte, bool) {
	return func(line []byte, terminated bool) {
		e := sdkparity.LineEvent(dir, line)
		e.Unterminated = !terminated
		log.Record(e)
	}
}

func copyLines(from io.Reader, to io.Writer, seen func(line []byte, terminated bool)) {
	reader := bufio.NewReaderSize(from, 1<<20)
	for {
		line, err := reader.ReadBytes('\n')
		if len(line) > 0 {
			seen(bytes.CutSuffix(line, []byte("\n")))
			_, _ = to.Write(line)
		}
		if err != nil {
			return
		}
	}
}

func writeJSON(path string, v any) error {
	encoded, err := json.MarshalIndent(v, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(path, append(encoded, '\n'), 0o644)
}
