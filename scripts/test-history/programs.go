package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/testhistory"
)

const (
	// The rust/ workspace on 22 cores (2026-12-26): attn-chats plays kept 5 cores busy, the other 154 programs about one each.
	coresPerProgram = 4
	// The largest of the 155 programs of rust/ peaked at 2.2 GB, the next at 0.4 GB (2026-12-26).
	memoryPerProgram = 3 << 30
)

type programEnd struct {
	program testCommand
	output  []byte
	err     error
}

func runProgramsSideBySide(request captureRequest, working *testhistory.Working) (testhistory.Ending, error) {
	built, err := os.ReadFile(working.ResultsPath)
	if err != nil {
		return testhistory.Ending{FinishedAt: time.Now()}, err
	}
	results, err := os.OpenFile(working.ResultsPath, os.O_WRONLY|os.O_APPEND, 0o644)
	if err != nil {
		return testhistory.Ending{FinishedAt: time.Now()}, err
	}
	defer func() { _ = results.Close() }()
	signals := make(chan os.Signal, 4)
	signal.Notify(signals, syscall.SIGINT, syscall.SIGTERM, syscall.SIGHUP)
	defer signal.Stop(signals)

	waiting, err := testCommands(request, testhistory.CargoTestPrograms(built), working)
	if err != nil {
		return testhistory.Ending{FinishedAt: time.Now()}, err
	}
	ended := make(chan programEnd)
	running := map[*exec.Cmd]bool{}
	exit := testhistory.Exit{}
	var interrupted []byte
	started, atOnce := 0, 0
	for len(waiting) > 0 || len(running) > 0 {
		for len(waiting) > 0 && (len(running) == 0 || roomForAnother(len(running), runtime.NumCPU(), availableMemoryBytes())) {
			program := waiting[0]
			waiting = waiting[1:]
			var output bytes.Buffer
			program.command.Stdout, program.command.Stderr = &output, &output
			err := program.command.Start()
			running[program.command] = true
			started++
			atOnce = max(atOnce, len(running))
			go func() {
				if err == nil {
					err = program.command.Wait()
				}
				ended <- programEnd{program, output.Bytes(), err}
			}()
		}
		select {
		case end := <-ended:
			delete(running, end.program.command)
			said := append([]byte(end.program.heading), end.output...)
			switch {
			case end.err == nil:
				_, _ = results.Write(said)
			case exit.Signal != "":
				if interrupted == nil || end.program.heading != "" {
					interrupted = said
				}
			default:
				exit.Code = 101
				said = fmt.Appendf(said, "%s\n\nCaused by:\n  process didn't exit successfully: %v\n", end.program.failure, end.err)
				_, _ = results.Write(said)
			}
			_, _ = os.Stdout.Write(said)
		case sig := <-signals:
			waiting = nil
			exit = testhistory.Exit{Code: 128 + int(sig.(syscall.Signal)), Signal: signalName(sig.(syscall.Signal))}
			for command := range running {
				if command.Process != nil {
					_ = command.Process.Signal(sig)
				}
			}
		}
	}
	_, _ = results.Write(interrupted)
	fmt.Printf("test-history: ran %d programs, at most %d at once\n", started, atOnce)
	return testhistory.Ending{FinishedAt: time.Now(), Exit: &exit}, nil
}

// A program that has just started has not taken its memory yet, so each running one counts as if it had taken none.
func roomForAnother(running, cores int, available uint64) bool {
	return running < cores/coresPerProgram && available >= uint64(running+1)*memoryPerProgram
}

type testCommand struct {
	command *exec.Cmd
	heading string
	failure string
}

func testCommands(request captureRequest, programs []testhistory.CargoTestProgram, working *testhistory.Working) ([]testCommand, error) {
	starts, err := cargoStarts(request)
	if err != nil {
		return nil, err
	}
	var commands []testCommand
	if slices.ContainsFunc(programs, func(p testhistory.CargoTestProgram) bool { return strings.HasSuffix(p.Unit, " --lib") }) {
		doc := exec.Command("cargo", slices.Concat([]string{"test", "--doc", "--color=never"}, request.cargoArguments)...)
		doc.Env = os.Environ()
		commands = append(commands, testCommand{command: doc, failure: "error: a doc test failed"})
	}
	for _, start := range starts {
		at := slices.IndexFunc(programs, func(p testhistory.CargoTestProgram) bool {
			return filepath.Base(p.Executable) == filepath.Base(start.Command[0])
		})
		if at < 0 {
			return nil, fmt.Errorf("cargo starts %s, which it did not name when it built the tests", start.Command[0])
		}
		program := programs[at]
		kind := ""
		if !strings.Contains(program.Unit, " --test ") {
			kind = "unittests "
		}
		cmd := exec.Command(start.Command[0], start.Command[1:]...)
		cmd.Dir, cmd.Env = start.Folder, start.Env
		commands = append(commands, testCommand{
			command: cmd,
			heading: fmt.Sprintf("     Running %s%s (%s)\n", kind, program.Source, program.Executable),
			failure: fmt.Sprintf("\nerror: test failed, to rerun pass `%s`", strings.Replace(program.Unit, "cargo ", "-p ", 1)),
		})
	}
	for _, c := range commands {
		c.command.Env = append(c.command.Env, "ATTN_TEST_RESULTS="+working.ResultsPath)
		c.command.ExtraFiles = []*os.File{working.Lock()}
	}
	return commands, nil
}

type cargoStart struct {
	Folder  string   `json:"folder"`
	Command []string `json:"command"`
	Env     []string `json:"env"`
}

// cargoStarts asks cargo how it would start each test program. Cargo hands a program to the runner its configuration
// names, in the folder and with the environment that the program would have had.
func cargoStarts(request captureRequest) ([]cargoStart, error) {
	self, err := os.Executable()
	if err != nil {
		return nil, err
	}
	dir, err := os.MkdirTemp("", "attn-cargo-starts-")
	if err != nil {
		return nil, err
	}
	defer func() { _ = os.RemoveAll(dir) }()
	path := filepath.Join(dir, "starts.jsonl")
	runner := fmt.Sprintf(`target."cfg(all())".runner=[%q, %q, %q]`, self, noteCargoStart, path)
	cargo := exec.Command("cargo", slices.Concat([]string{"test", "--tests", "--color=never", "--config", runner}, request.cargoArguments)...)
	if said, err := cargo.CombinedOutput(); err != nil {
		return nil, fmt.Errorf("cargo did not say how it starts the tests: %w\n%s", err, said)
	}
	noted, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer func() { _ = noted.Close() }()
	var starts []cargoStart
	for decoder := json.NewDecoder(noted); decoder.More(); {
		var start cargoStart
		if err := decoder.Decode(&start); err != nil {
			return nil, err
		}
		starts = append(starts, start)
	}
	return starts, nil
}

const noteCargoStart = "note-cargo-start"

func noteStart(args []string) int {
	folder, err := os.Getwd()
	if err == nil {
		var notes *os.File
		if notes, err = os.OpenFile(args[0], os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600); err == nil {
			err = json.NewEncoder(notes).Encode(cargoStart{Folder: folder, Command: args[1:], Env: os.Environ()})
			_ = notes.Close()
		}
	}
	if err != nil {
		fmt.Fprintf(os.Stderr, "test-history: %v\n", err)
		return 1
	}
	return 0
}
