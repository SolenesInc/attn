package main

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http/httptest"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"runtime"
	"slices"
	"sort"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/sdkparity"
)

type runSpec struct {
	scenario     sdkparity.Scenario
	scenarioPath string
	fetched      fetched
	versionDir   string
	root         string
	tripwire     time.Duration
}

type runResult struct {
	recording sdkparity.Recording
	duration  time.Duration
	refused   []string
}

type driverRun struct {
	Scenario   string         `json:"scenario"`
	SDK        string         `json:"sdk"`
	Executable string         `json:"executable"`
	Cwd        string         `json:"cwd"`
	Out        string         `json:"out"`
	API        string         `json:"api"`
	MCPServers map[string]any `json:"mcpServers"`
}

func runReference(spec runSpec) (runResult, error) {
	root := spec.root
	rules, err := fakeclaudeapi.ScenarioScript(spec.scenario)
	if err != nil {
		return runResult{}, err
	}
	for _, dir := range []string{"home/.claude", "home/.anthropic", "work", "bin", "tap", "driver"} {
		if err := os.MkdirAll(filepath.Join(root, dir), 0o755); err != nil {
			return runResult{}, err
		}
	}
	for name, content := range spec.scenario.Files {
		path := filepath.Join(root, filepath.FromSlash(name))
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			return runResult{}, err
		}
		if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
			return runResult{}, err
		}
	}
	work := filepath.Join(root, "work")
	if err := fakeclaudeapi.WriteClaudeConfigFor(spec.fetched.CLI, filepath.Join(root, "home", ".claude"), work); err != nil {
		return runResult{}, err
	}
	model := fakeclaudeapi.New()
	model.Script(rules)
	model.RecordRequests()
	api := httptest.NewServer(model)
	defer api.Close()
	refusedLog := filepath.Join(root, "refused-hosts.log")
	proxy, err := startRefusingProxy(refusedLog)
	if err != nil {
		return runResult{}, err
	}
	defer proxy.Close()

	self, err := os.Executable()
	if err != nil {
		return runResult{}, err
	}
	tapPath := filepath.Join(root, "bin", "claude")
	if err := os.Symlink(self, tapPath); err != nil {
		return runResult{}, err
	}
	if err := writeJSON(filepath.Join(root, "bin", "tap.json"), tapConfig{CLI: filepath.Join(spec.versionDir, "cli", "claude"), Out: filepath.Join(root, "tap")}); err != nil {
		return runResult{}, err
	}
	mcpServers, stopMCP, err := startMCPServers(spec.scenario, root, self)
	if err != nil {
		return runResult{}, err
	}
	defer stopMCP()
	run := driverRun{
		Scenario: spec.scenarioPath, SDK: filepath.Join(spec.versionDir, "sdk", "sdk.mjs"), Executable: tapPath,
		Cwd: work, Out: filepath.Join(root, "driver"), API: api.URL, MCPServers: mcpServers,
	}
	runFile := filepath.Join(root, "run.json")
	if err := writeJSON(runFile, run); err != nil {
		return runResult{}, err
	}
	path, err := basePath()
	if err != nil {
		return runResult{}, err
	}
	base := baseEnv(root, api.URL, proxy.addr, path)
	driverLog, err := os.Create(filepath.Join(root, "driver.log"))
	if err != nil {
		return runResult{}, err
	}
	defer driverLog.Close()
	nodePath, err := nodeBinary()
	if err != nil {
		return runResult{}, err
	}
	node := exec.Command(nodePath, filepath.Join(repoRoot(), "scripts", "sdk-parity", "node", "driver.mjs"), runFile)
	node.Env = base
	node.Dir = work
	node.Stdout, node.Stderr = driverLog, driverLog
	node.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	signals := make(chan os.Signal, 1)
	signal.Notify(signals, syscall.SIGINT, syscall.SIGTERM, syscall.SIGHUP)
	defer signal.Stop(signals)
	started := time.Now()
	if err := node.Start(); err != nil {
		return runResult{}, err
	}
	finished := make(chan error, 1)
	go func() {
		err := node.Wait()
		finished <- errors.Join(err, awaitTaps(filepath.Join(root, "tap")))
	}()
	var runErr error
	select {
	case runErr = <-finished:
	case <-time.After(spec.tripwire):
		runErr = fmt.Errorf("the run passed its tripwire of %s; see %s", spec.tripwire, root)
	case sig := <-signals:
		runErr = interrupted{signal: sig.(syscall.Signal)}
	}
	duration := time.Since(started)
	runErr = errors.Join(runErr, endGroup(node.Process.Pid))
	for _, pgid := range tapGroups(filepath.Join(root, "tap")) {
		runErr = errors.Join(runErr, endGroup(pgid))
	}
	if runErr != nil {
		return runResult{}, fmt.Errorf("%w; driver log: %s", runErr, filepath.Join(root, "driver.log"))
	}
	refused, err := refusedHosts(refusedLog)
	if err != nil {
		return runResult{}, err
	}
	rec, err := assemble(spec, base)
	if err != nil {
		return runResult{}, err
	}
	portable := sdkparity.PortableText(root, fakeclaudeapi.APIKey)
	ids := sdkparity.RunIDs(rec)
	mask := sdkparity.MaskRunIDsText(ids)
	rec.API = model.Requests(func(body []byte) []byte { return []byte(mask(portable(string(body)))) })
	rec.Meta.DurationMS = float64(duration.Milliseconds())
	rec = sdkparity.MaskRunIDs(sdkparity.Portable(rec, root, fakeclaudeapi.APIKey), ids)
	return runResult{recording: sdkparity.Scrub(rec), duration: duration, refused: refused}, nil
}

type interrupted struct{ signal syscall.Signal }

func (i interrupted) Error() string { return "interrupted by " + signalName(i.signal) }

func endGroup(pgid int) error {
	if syscall.Kill(-pgid, 0) != nil {
		return nil
	}
	_ = syscall.Kill(-pgid, syscall.SIGKILL)
	return fmt.Errorf("process group %d outlived the run", pgid)
}

func awaitTaps(dir string) error {
	locks, err := filepath.Glob(filepath.Join(dir, "*.lock"))
	if err != nil {
		return err
	}
	for _, path := range locks {
		lock, err := os.Open(path)
		if err != nil {
			return err
		}
		err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX)
		lock.Close()
		if err != nil {
			return err
		}
	}
	return nil
}

func tapGroups(dir string) []int {
	pids, _ := filepath.Glob(filepath.Join(dir, "*", "pids"))
	var groups []int
	for _, path := range pids {
		data, err := os.ReadFile(path)
		if err != nil {
			continue
		}
		if pid, err := strconv.Atoi(strings.TrimSpace(string(data))); err == nil && pid > 1 {
			groups = append(groups, pid)
		}
	}
	return groups
}

func tapDirs(dir string) ([]string, error) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil, err
	}
	var procs []int
	for _, e := range entries {
		if n, err := strconv.Atoi(e.Name()); err == nil && e.IsDir() {
			procs = append(procs, n)
		}
	}
	sort.Ints(procs)
	var dirs []string
	for _, n := range procs {
		dirs = append(dirs, filepath.Join(dir, strconv.Itoa(n)))
	}
	return dirs, nil
}

func assemble(spec runSpec, base []string) (sdkparity.Recording, error) {
	scenarioData, err := os.ReadFile(spec.scenarioPath)
	if err != nil {
		return sdkparity.Recording{}, err
	}
	sum := sha256.Sum256(scenarioData)
	rec := sdkparity.Recording{Meta: sdkparity.Meta{
		Scenario: spec.scenario.Name, ScenarioSHA256: hex.EncodeToString(sum[:]),
		SDK: spec.fetched.SDK, CLI: spec.fetched.CLI, Platform: runtime.GOOS + "-" + runtime.GOARCH,
	}}
	dirs, err := tapDirs(filepath.Join(spec.root, "tap"))
	if err != nil {
		return rec, err
	}
	type timed struct {
		at    int64
		event sdkparity.WireEvent
	}
	var events []timed
	for proc, dir := range dirs {
		var raw rawSpawn
		data, err := os.ReadFile(filepath.Join(dir, "spawn.json"))
		if err != nil {
			return rec, err
		}
		if err := json.Unmarshal(data, &raw); err != nil {
			return rec, err
		}
		rec.Spawns = append(rec.Spawns, sdkparity.Spawn{Argv: raw.Argv[1:], Env: envDelta(base, raw.Env), Cwd: raw.Cwd})
		lines, err := readLines(filepath.Join(dir, "wire.jsonl"))
		if err != nil {
			return rec, err
		}
		for _, line := range lines {
			var e tapEvent
			if err := json.Unmarshal([]byte(line), &e); err != nil {
				return rec, fmt.Errorf("%s: %w", dir, err)
			}
			events = append(events, timed{
				at:    raw.StartUS + int64(e.T*1000),
				event: sdkparity.WireEvent{T: e.T, Proc: proc, Dir: e.Dir, Line: e.Line, Raw: e.Raw, Signal: e.Signal, Code: e.Code},
			})
		}
	}
	sort.SliceStable(events, func(i, j int) bool { return events[i].at < events[j].at })
	for _, e := range events {
		rec.Wire = append(rec.Wire, e.event)
	}
	for name, into := range map[string]*[]json.RawMessage{
		"yielded": &rec.Yielded, "callbacks": &rec.Callbacks, "calls": &rec.Calls, "errors": &rec.Errors,
	} {
		lines, err := readLines(filepath.Join(spec.root, "driver", name+".jsonl"))
		if err != nil {
			return rec, err
		}
		for _, line := range lines {
			*into = append(*into, json.RawMessage(line))
		}
	}
	return rec, nil
}

func envDelta(base, env []string) []string {
	baseVars := envMap(base)
	vars := envMap(env)
	var delta []string
	for k, v := range vars {
		old, ok := baseVars[k]
		switch {
		case !ok:
			delta = append(delta, "+"+k+"="+v)
		case old != v:
			delta = append(delta, "~"+k+"="+v)
		}
	}
	for k := range baseVars {
		if _, ok := vars[k]; !ok {
			delta = append(delta, "-"+k)
		}
	}
	slices.Sort(delta)
	return delta
}

func envMap(env []string) map[string]string {
	vars := map[string]string{}
	for _, e := range env {
		k, v, _ := strings.Cut(e, "=")
		vars[k] = v
	}
	return vars
}
