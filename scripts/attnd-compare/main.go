// Command attnd-compare runs the Go and the Rust attnd with the same arguments on equal scratch homes, and compares what
// they print, how they end and every file that they leave.
//
//	bash scripts/attnd-compare/run.sh
//	bash scripts/attnd-compare/run.sh -only '^pr '
package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"io/fs"
	"log"
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/buildinfo"
)

type testCase struct {
	Name  string            `json:"name"`
	Args  []string          `json:"args"`
	Stdin string            `json:"stdin"`
	Env   map[string]string `json:"env"`
	// Setup is a shell script that makes the scratch home. It sees HOME, DATA, TMPDIR, ROOT, CASES and ATTND.
	Setup string `json:"setup"`
	// Serve runs beside the command and is ready when it prints a line.
	Serve string `json:"serve"`
	// Interrupt is a text that the command prints before it gets SIGINT.
	Interrupt string `json:"interrupt"`
	// Mask names more text that depends on the moment, as regular expressions.
	Mask []string `json:"mask"`
	// Differs is the reason why the two programs may differ here. A case that has one and shows no difference fails.
	Differs string `json:"differs"`
	// Rust is how the Rust program ends and a part of what it prints there, such as "exit 1: refusing to run".
	Rust string `json:"rust"`

	file string
}

// A command that is still running after this hangs. The slowest one waits 15 s for a daemon that does not answer.
const hangsAfter = 60 * time.Second

var moments = []*regexp.Regexp{
	regexp.MustCompile(`\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})?`),
	regexp.MustCompile(`\d{8}T\d{6}(\.\d+)?Z`),
}

type outcome struct {
	stdout, stderr, end string
	files               map[string]string
}

func main() {
	log.SetFlags(0)
	goProgram := flag.String("go", "", "the Go attnd")
	rustProgram := flag.String("rust", "", "the Rust attnd")
	casesDir := flag.String("cases", "scripts/attnd-compare/cases", "folder of *.jsonl files with one case on each line")
	only := flag.String("only", "", "run the cases whose name matches this regular expression")
	flag.Parse()
	if *goProgram == "" || *rustProgram == "" {
		log.Fatal("attnd-compare: -go and -rust are required; scripts/attnd-compare/run.sh gives both")
	}
	cases, err := readCases(*casesDir, regexp.MustCompile(*only))
	if err != nil {
		log.Fatal(err)
	}
	// A socket's path has to fit in 104 bytes on macOS, so the folder is not in TMPDIR.
	work, err := os.MkdirTemp("/tmp", "ac")
	if err != nil {
		log.Fatal(err)
	}
	failed := compareAll(work, cases, *goProgram, *rustProgram, *casesDir)
	if err := os.RemoveAll(work); err != nil {
		log.Print(err)
	}
	log.Printf("%d cases, %d with a problem", len(cases), failed)
	if failed > 0 || len(cases) == 0 {
		os.Exit(1)
	}
}

func readCases(dir string, only *regexp.Regexp) ([]testCase, error) {
	paths, err := filepath.Glob(filepath.Join(dir, "*.jsonl"))
	if err != nil {
		return nil, err
	}
	var cases []testCase
	seen := map[string]bool{}
	for _, path := range paths {
		raw, err := os.ReadFile(path)
		if err != nil {
			return nil, err
		}
		for number, line := range bytes.Split(raw, []byte("\n")) {
			if len(bytes.TrimSpace(line)) == 0 {
				continue
			}
			read := json.NewDecoder(bytes.NewReader(line))
			read.DisallowUnknownFields()
			one := testCase{file: filepath.Base(path)}
			if err := read.Decode(&one); err != nil {
				return nil, fmt.Errorf("%s:%d: %w", path, number+1, err)
			}
			if one.Name == "" || seen[one.Name] {
				return nil, fmt.Errorf("%s:%d: the name %q is empty or used twice", path, number+1, one.Name)
			}
			seen[one.Name] = true
			if only.MatchString(one.Name) {
				cases = append(cases, one)
			}
		}
	}
	return cases, nil
}

func compareAll(work string, cases []testCase, goProgram, rustProgram, casesDir string) int {
	casesDir, err := filepath.Abs(casesDir)
	if err != nil {
		log.Fatal(err)
	}
	programs := map[string]string{}
	for name, path := range map[string]string{"go": goProgram, "rust": rustProgram} {
		raw, err := os.ReadFile(path)
		if err != nil {
			log.Fatal(err)
		}
		stamped, err := buildinfo.Patch(raw, buildinfo.Override{
			Version: "1.2.3", Channel: "beta", BuildTime: "2026-01-02T03:04:05Z", SourceFingerprint: "tree:abc",
			GitCommit: "0123456789abcdef0123456789abcdef01234567", SnapshotFormat: "7",
		})
		if err != nil {
			log.Fatalf("stamp %s: %v", path, err)
		}
		programs[name] = filepath.Join(work, name)
		if err := os.WriteFile(programs[name], stamped, 0o755); err != nil {
			log.Fatal(err)
		}
	}
	var failed int
	var mu sync.Mutex
	var group sync.WaitGroup
	turns := make(chan struct{}, runtime.NumCPU())
	for number, one := range cases {
		group.Go(func() {
			turns <- struct{}{}
			defer func() { <-turns }()
			problem := compare(filepath.Join(work, fmt.Sprint(number)), one, programs, casesDir)
			mu.Lock()
			defer mu.Unlock()
			if problem != "" {
				failed++
				log.Printf("DIFFERENT %s: %s\n%s", one.file, one.Name, problem)
			}
		})
	}
	group.Wait()
	return failed
}

func compare(root string, one testCase, programs map[string]string, casesDir string) string {
	var ran [2]outcome
	for i, name := range []string{"go", "rust"} {
		var err error
		if ran[i], err = run(root, one, programs[name], casesDir); err != nil {
			return fmt.Sprintf("  %s: %v", name, err)
		}
	}
	var out strings.Builder
	differ := func(what, inGo, inRust string) {
		if inGo != inRust {
			fmt.Fprintf(&out, "  %s\n    go:   %q\n    rust: %q\n", what, clip(inGo), clip(inRust))
		}
	}
	differ("end", ran[0].end, ran[1].end)
	differ("stdout", ran[0].stdout, ran[1].stdout)
	differ("stderr", ran[0].stderr, ran[1].stderr)
	names := maps.Clone(ran[0].files)
	maps.Copy(names, ran[1].files)
	for _, name := range slices.Sorted(maps.Keys(names)) {
		differ("file "+name, ran[0].files[name], ran[1].files[name])
	}
	if one.Differs != "" {
		if out.Len() == 0 {
			return "  the case says that the programs differ, and they do not"
		}
		end, said, _ := strings.Cut(one.Rust, ": ")
		if said == "" || end != ran[1].end || !strings.Contains(ran[1].stdout+ran[1].stderr, said) {
			return fmt.Sprintf("  the case says of the Rust program %q, and it gave\n    %s: %q\n", one.Rust, ran[1].end, clip(ran[1].stdout+ran[1].stderr))
		}
		return ""
	}
	return out.String()
}

func clip(text string) string {
	const shown = 600
	if len(text) > shown {
		return text[:shown] + "..."
	}
	return text
}

func run(root string, one testCase, program, casesDir string) (result outcome, err error) {
	if err := os.RemoveAll(root); err != nil {
		return result, err
	}
	home, tmp, bin := filepath.Join(root, "h"), filepath.Join(root, "t"), filepath.Join(root, "b")
	data := filepath.Join(home, ".attn")
	for _, dir := range []string{home, tmp, bin} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			return result, err
		}
	}
	attnd := filepath.Join(bin, "attnd")
	if err := os.Link(program, attnd); err != nil {
		return result, err
	}
	places := strings.NewReplacer("$HOME", home, "$DATA", data, "$TMPDIR", tmp, "$ROOT", root, "$CASES", casesDir)
	env := []string{"HOME=" + home, "TMPDIR=" + tmp, "PATH=" + bin + ":" + os.Getenv("PATH"), "LANG=C.UTF-8", "TZ=UTC"}
	for name, value := range one.Env {
		env = append(env, name+"="+places.Replace(value))
	}
	shellEnv := append(slices.Clone(env), "DATA="+data, "ROOT="+root, "ATTND="+attnd, "CASES="+casesDir)
	ctx, cancel := context.WithTimeout(context.Background(), hangsAfter)
	defer cancel()
	if one.Setup != "" {
		setup := exec.CommandContext(ctx, "bash", "-euc", one.Setup)
		setup.Dir, setup.Env = home, shellEnv
		if output, err := setup.CombinedOutput(); err != nil {
			return result, fmt.Errorf("setup: %w: %s", err, output)
		}
	}
	if one.Serve != "" {
		stop, err := serve(home, shellEnv, one.Serve)
		if err != nil {
			return result, err
		}
		defer stop()
	}
	args := make([]string, len(one.Args))
	for i, arg := range one.Args {
		args[i] = places.Replace(arg)
	}
	command := exec.CommandContext(ctx, attnd, args...)
	command.Dir, command.Env = home, env
	command.Stdin = strings.NewReader(one.Stdin)
	var stdout, stderr bytes.Buffer
	command.Stdout, command.Stderr = &stdout, &stderr
	if one.Interrupt != "" {
		interrupt := func() { _ = command.Process.Signal(syscall.SIGINT) }
		command.Stdout = &interrupter{to: &stdout, on: []byte(one.Interrupt), do: interrupt}
	}
	ended := command.Run()
	if ctx.Err() != nil {
		return result, fmt.Errorf("still ran after %s; stdout %q, stderr %q", hangsAfter, stdout.String(), stderr.String())
	}
	var exit *exec.ExitError
	if ended != nil && !errors.As(ended, &exit) {
		return result, ended
	}
	masks := slices.Clone(moments)
	for _, mask := range one.Mask {
		compiled, err := regexp.Compile(mask)
		if err != nil {
			return result, err
		}
		masks = append(masks, compiled)
	}
	masked := func(text string) string {
		for _, moment := range masks {
			text = moment.ReplaceAllString(text, "<moment>")
		}
		return text
	}
	files, err := tree(home, masked)
	result = outcome{stdout: masked(stdout.String()), stderr: masked(stderr.String()), end: command.ProcessState.String(), files: files}
	return result, err
}

func serve(dir string, env []string, script string) (stop func(), err error) {
	server := exec.Command("bash", "-euc", "exec "+script)
	server.Dir, server.Env = dir, env
	var stderr bytes.Buffer
	server.Stderr = &stderr
	stdout, err := server.StdoutPipe()
	if err != nil {
		return nil, err
	}
	if err := server.Start(); err != nil {
		return nil, err
	}
	output := bufio.NewReader(stdout)
	_, unready := output.ReadString('\n')
	drained := make(chan struct{})
	go func() {
		defer close(drained)
		_, _ = io.Copy(io.Discard, output)
	}()
	stop = func() {
		_ = server.Process.Kill()
		<-drained
		_ = server.Wait()
	}
	if unready != nil {
		stop()
		return nil, fmt.Errorf("serve: %w before it was ready: %s", unready, stderr.String())
	}
	return stop, nil
}

type interrupter struct {
	to *bytes.Buffer
	on []byte
	do func()
}

func (i *interrupter) Write(text []byte) (int, error) {
	n, err := i.to.Write(text)
	if i.on != nil && bytes.Contains(i.to.Bytes(), i.on) {
		i.on = nil
		i.do()
	}
	return n, err
}

func tree(root string, masked func(string) string) (map[string]string, error) {
	files := map[string]string{}
	err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		name, err := filepath.Rel(root, path)
		if err != nil {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		content := ""
		switch {
		case info.Mode().IsRegular():
			raw, err := os.ReadFile(path)
			if err != nil && !errors.Is(err, fs.ErrPermission) {
				return err
			}
			content = masked(string(raw))
		case info.Mode()&fs.ModeSymlink != 0:
			if content, err = os.Readlink(path); err != nil {
				return err
			}
		}
		files[masked(name)] = info.Mode().String() + " " + content
		return nil
	})
	return files, err
}
