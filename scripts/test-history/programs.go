package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/BurntSushi/toml"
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

	waiting, err := testCommands(request, built, working)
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

type cargoMetadata struct {
	Packages      []cargoPackage `json:"packages"`
	WorkspaceRoot string         `json:"workspace_root"`
}

type cargoPackage struct {
	ID           string            `json:"id"`
	Name         string            `json:"name"`
	Version      string            `json:"version"`
	ManifestPath string            `json:"manifest_path"`
	Authors      []string          `json:"authors"`
	Description  string            `json:"description"`
	Homepage     string            `json:"homepage"`
	Repository   string            `json:"repository"`
	License      string            `json:"license"`
	LicenseFile  string            `json:"license_file"`
	Readme       string            `json:"readme"`
	RustVersion  string            `json:"rust_version"`
	Targets      []cargoMetaTarget `json:"targets"`
}

type cargoMetaTarget struct {
	Kind    []string `json:"kind"`
	Name    string   `json:"name"`
	SrcPath string   `json:"src_path"`
	Doctest bool     `json:"doctest"`
}

func testCommands(request captureRequest, built []byte, working *testhistory.Working) ([]testCommand, error) {
	programs := testhistory.CargoTestPrograms(built)
	bins := testhistory.CargoBinExecutables(built)
	manifestArg := manifestPathArg(request.cargoArguments)
	meta, err := readCargoMetadata(manifestArg)
	if err != nil {
		return nil, err
	}
	byID := map[string]cargoPackage{}
	byManifest := map[string]cargoPackage{}
	for _, pkg := range meta.Packages {
		byID[pkg.ID] = pkg
		byManifest[pkg.ManifestPath] = pkg
	}

	cwd, err := os.Getwd()
	if err != nil {
		return nil, err
	}
	configDir := cwd
	if manifestArg != "" {
		if abs, absErr := filepath.Abs(manifestArg); absErr == nil {
			configDir = filepath.Dir(abs)
		}
	}
	cargoPath, err := exec.LookPath("cargo")
	if err != nil {
		cargoPath = "cargo"
	}
	configEnv := readCargoConfigEnv(configDir)
	testArgs := extractTestBinaryArgs(request.cargoArguments)

	var commands []testCommand
	docPkgs := docTestPackages(programs, byID, byManifest)
	if len(docPkgs) > 0 {
		docArgs := docTestCargoArgs(request.cargoArguments, docPkgs)
		doc := exec.Command("cargo", docArgs...)
		doc.Env = os.Environ()
		commands = append(commands, testCommand{command: doc, failure: "error: a doc test failed"})
	}
	for _, program := range programs {
		pkg, hasPkg := byID[program.PackageID]
		if !hasPkg {
			pkg, hasPkg = byManifest[program.ManifestPath]
		}
		dir := filepath.Dir(program.ManifestPath)
		if dir == "" || dir == "." {
			dir = cwd
		}
		kind := ""
		if !strings.Contains(program.Unit, " --test ") {
			kind = "unittests "
		}
		cmd := exec.Command(program.Executable, testArgs...)
		cmd.Dir = dir
		cmd.Env = buildTestEnv(os.Environ(), configEnv, cargoPath, program.ManifestPath, pkg, hasPkg, bins[program.PackageID])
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

func readCargoMetadata(manifestArg string) (cargoMetadata, error) {
	args := []string{"metadata", "--no-deps", "--format-version", "1"}
	if manifestArg != "" {
		args = append(args, "--manifest-path", manifestArg)
	}
	out, err := exec.Command("cargo", args...).Output()
	if err != nil {
		var exitErr *exec.ExitError
		if errors.As(err, &exitErr) {
			return cargoMetadata{}, fmt.Errorf("cargo metadata failed: %w\n%s", err, exitErr.Stderr)
		}
		return cargoMetadata{}, fmt.Errorf("cargo metadata failed: %w", err)
	}
	var meta cargoMetadata
	if err := json.Unmarshal(out, &meta); err != nil {
		return cargoMetadata{}, fmt.Errorf("decode cargo metadata: %w", err)
	}
	return meta, nil
}

func manifestPathArg(args []string) string {
	for i := 0; i < len(args); i++ {
		if args[i] == "--" {
			break
		}
		if value, ok := strings.CutPrefix(args[i], "--manifest-path="); ok {
			return value
		}
		if args[i] == "--manifest-path" && i+1 < len(args) {
			return args[i+1]
		}
	}
	return ""
}

type cargoEnvRule struct {
	value string
	force bool
}

func readCargoConfigEnv(startDir string) map[string]cargoEnvRule {
	var files []string
	if home := os.Getenv("CARGO_HOME"); home != "" {
		files = append(files, cargoConfigCandidates(home)...)
	} else if homeDir, err := os.UserHomeDir(); err == nil {
		files = append(files, cargoConfigCandidates(filepath.Join(homeDir, ".cargo"))...)
	}
	var ancestors []string
	dir := startDir
	for {
		ancestors = append(ancestors, dir)
		parent := filepath.Dir(dir)
		if parent == dir {
			break
		}
		dir = parent
	}
	for i := len(ancestors) - 1; i >= 0; i-- {
		files = append(files, cargoConfigCandidates(filepath.Join(ancestors[i], ".cargo"))...)
	}

	rules := map[string]cargoEnvRule{}
	for _, file := range files {
		data, err := os.ReadFile(file)
		if err != nil {
			continue
		}
		var doc struct {
			Env map[string]any `toml:"env"`
		}
		if err := toml.Unmarshal(data, &doc); err != nil {
			continue
		}
		baseDir := filepath.Dir(filepath.Dir(file))
		for k, raw := range doc.Env {
			switch v := raw.(type) {
			case string:
				rules[k] = cargoEnvRule{value: v}
			case map[string]any:
				val, ok := v["value"].(string)
				if !ok {
					continue
				}
				if rel, _ := v["relative"].(bool); rel && !filepath.IsAbs(val) {
					val = filepath.Join(baseDir, val)
				}
				force, _ := v["force"].(bool)
				rules[k] = cargoEnvRule{value: val, force: force}
			}
		}
	}
	return rules
}

func cargoConfigCandidates(cargoDir string) []string {
	return []string{filepath.Join(cargoDir, "config"), filepath.Join(cargoDir, "config.toml")}
}

func buildTestEnv(base []string, configEnv map[string]cargoEnvRule, cargoPath, manifestPath string, pkg cargoPackage, hasPkg bool, pkgBins map[string]string) []string {
	envMap := map[string]string{}
	var order []string
	set := func(k, v string) {
		if _, exists := envMap[k]; !exists {
			order = append(order, k)
		}
		envMap[k] = v
	}
	for _, entry := range base {
		if k, v, ok := strings.Cut(entry, "="); ok {
			set(k, v)
		}
	}
	for k, rule := range configEnv {
		if _, exists := envMap[k]; !exists || rule.force {
			set(k, rule.value)
		}
	}
	set("CARGO", cargoPath)
	set("CARGO_PRIMARY_PACKAGE", "1")
	if manifestPath != "" {
		set("CARGO_MANIFEST_DIR", filepath.Dir(manifestPath))
		set("CARGO_MANIFEST_PATH", manifestPath)
	}
	if hasPkg {
		major, minor, patch, pre := splitSemver(pkg.Version)
		set("CARGO_PKG_NAME", pkg.Name)
		set("CARGO_PKG_VERSION", pkg.Version)
		set("CARGO_PKG_VERSION_MAJOR", major)
		set("CARGO_PKG_VERSION_MINOR", minor)
		set("CARGO_PKG_VERSION_PATCH", patch)
		set("CARGO_PKG_VERSION_PRE", pre)
		set("CARGO_PKG_AUTHORS", strings.Join(pkg.Authors, ":"))
		set("CARGO_PKG_DESCRIPTION", pkg.Description)
		set("CARGO_PKG_HOMEPAGE", pkg.Homepage)
		set("CARGO_PKG_REPOSITORY", pkg.Repository)
		set("CARGO_PKG_LICENSE", pkg.License)
		set("CARGO_PKG_LICENSE_FILE", pkg.LicenseFile)
		set("CARGO_PKG_README", pkg.Readme)
		set("CARGO_PKG_RUST_VERSION", pkg.RustVersion)
	}
	for binName, exe := range pkgBins {
		set("CARGO_BIN_EXE_"+binName, exe)
	}
	out := make([]string, 0, len(order))
	for _, k := range order {
		out = append(out, k+"="+envMap[k])
	}
	return out
}

func splitSemver(version string) (major, minor, patch, pre string) {
	mainPart, rest, hasPre := strings.Cut(version, "-")
	if hasPre {
		pre, _, _ = strings.Cut(rest, "+")
	} else {
		mainPart, _, _ = strings.Cut(mainPart, "+")
	}
	nums := strings.Split(mainPart, ".")
	if len(nums) > 0 {
		major = nums[0]
	}
	if len(nums) > 1 {
		minor = nums[1]
	}
	if len(nums) > 2 {
		patch = nums[2]
	}
	return major, minor, patch, pre
}

func cargoOptionTakesValue(arg string) bool {
	switch arg {
	case "-p", "--package", "--exclude", "-F", "--features", "--profile",
		"--target", "--target-dir", "--manifest-path", "--bin", "--test",
		"--example", "--bench", "-j", "--jobs", "--color", "--message-format",
		"--config", "--timings":
		return true
	}
	return false
}

func extractTestBinaryArgs(cargoArgs []string) []string {
	var filter string
	for i := 0; i < len(cargoArgs); i++ {
		arg := cargoArgs[i]
		if arg == "--" {
			var out []string
			if filter != "" {
				out = append(out, filter)
			}
			return append(out, cargoArgs[i+1:]...)
		}
		if strings.HasPrefix(arg, "-") {
			if cargoOptionTakesValue(arg) && i+1 < len(cargoArgs) {
				i++
			}
			continue
		}
		if filter == "" {
			filter = arg
		}
	}
	if filter != "" {
		return []string{filter}
	}
	return nil
}

func docTestPackages(programs []testhistory.CargoTestProgram, byID, byManifest map[string]cargoPackage) []string {
	seen := map[string]bool{}
	var pkgs []string
	for _, program := range programs {
		if !strings.HasSuffix(program.Unit, " --lib") {
			continue
		}
		pkg, ok := byID[program.PackageID]
		if !ok {
			pkg, ok = byManifest[program.ManifestPath]
		}
		if !ok || seen[pkg.Name] {
			continue
		}
		seen[pkg.Name] = true
		if packageHasDocTests(pkg) {
			pkgs = append(pkgs, pkg.Name)
		}
	}
	slices.Sort(pkgs)
	return pkgs
}

func packageHasDocTests(pkg cargoPackage) bool {
	hasDoctestLib := false
	for _, t := range pkg.Targets {
		if !t.Doctest {
			continue
		}
		for _, k := range t.Kind {
			if k == "lib" || k == "rlib" || k == "proc-macro" {
				hasDoctestLib = true
				break
			}
		}
	}
	if !hasDoctestLib {
		return false
	}
	root := filepath.Dir(pkg.ManifestPath)
	found := false
	_ = filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return nil
		}
		if d.IsDir() {
			name := d.Name()
			if name == "target" || name == "tests" || name == "benches" || name == "examples" || strings.HasPrefix(name, ".") {
				return filepath.SkipDir
			}
			return nil
		}
		if !strings.HasSuffix(p, ".rs") {
			return nil
		}
		data, readErr := os.ReadFile(p)
		if readErr != nil {
			return nil
		}
		for line := range bytes.Lines(data) {
			trimmed := strings.TrimSpace(string(line))
			if ((strings.HasPrefix(trimmed, "///") || strings.HasPrefix(trimmed, "//!")) && strings.Contains(trimmed, "```")) ||
				(strings.HasPrefix(trimmed, "#") && strings.Contains(trimmed, "doc") && strings.Contains(trimmed, "include_str!")) {
				found = true
				return fs.SkipAll
			}
		}
		return nil
	})
	return found
}

func docTestCargoArgs(cargoArgs, docPkgs []string) []string {
	out := []string{"test", "--doc", "--color=never"}
	for _, name := range docPkgs {
		out = append(out, "-p", name)
	}
	for i := 0; i < len(cargoArgs); i++ {
		arg := cargoArgs[i]
		if arg == "--" {
			out = append(out, cargoArgs[i:]...)
			break
		}
		switch {
		case arg == "--workspace" || arg == "--all":
			continue
		case arg == "-p" || arg == "--package" || arg == "--exclude":
			if i+1 < len(cargoArgs) {
				i++
			}
			continue
		case strings.HasPrefix(arg, "--package=") || strings.HasPrefix(arg, "-p=") || strings.HasPrefix(arg, "--exclude="):
			continue
		case len(arg) > 2 && strings.HasPrefix(arg, "-p"):
			continue
		default:
			out = append(out, arg)
			if cargoOptionTakesValue(arg) && i+1 < len(cargoArgs) {
				i++
				out = append(out, cargoArgs[i])
			}
		}
	}
	return out
}
