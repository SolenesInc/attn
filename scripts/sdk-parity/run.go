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
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/sdkparity"
)

type runSpec struct {
	scenario      sdkparity.Scenario
	scenarioPath  string
	fetched       fetched
	versionDir    string
	root          string
	tripwire      time.Duration
	standIn       *standIn
	extraEnv      []string
	sdkEntrypoint bool
	// port runs the Go port through scenario's queries in place of the TypeScript SDK.
	port bool
	// cli is the claude the tap runs in place of the pinned CLI in the cache.
	cli string
	// accounts runs against Anthropic's API, signed in to the subscription test account, in place of the fake API.
	accounts *accountsSpec
}

type accountsSpec struct {
	testAccounts  string
	tokenTripwire int
}

// standIn names the fakeagent binary that runs as claude instead of the real CLI: the player when recording names
// a recording folder, the scripted CLI otherwise.
type standIn struct {
	fakeagent string
	recording string
}

type runResult struct {
	recording sdkparity.Recording
	duration  time.Duration
	refused   []string
	tokens    int
}

type driverRun struct {
	Scenario   string         `json:"scenario"`
	SDK        string         `json:"sdk"`
	Executable string         `json:"executable"`
	Cwd        string         `json:"cwd"`
	Out        string         `json:"out"`
	Processes  string         `json:"processes"`
	API        string         `json:"api"`
	MCPServers map[string]any `json:"mcpServers"`
	Isolation  []string       `json:"isolation"`
	Zod        string         `json:"zod"`
}

func runReference(spec runSpec) (_ runResult, err error) {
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
	if spec.accounts != nil {
		home := filepath.Join(root, "home")
		defer func() { err = errors.Join(err, os.RemoveAll(home)) }()
		if out, err := exec.Command(spec.accounts.testAccounts, "install", "claude", home).CombinedOutput(); err != nil {
			return runResult{}, fmt.Errorf("%s install claude: %w\n%s", spec.accounts.testAccounts, err, out)
		}
	}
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

	claudePath, err := linkClaude(spec)
	if err != nil {
		return runResult{}, err
	}
	self, err := os.Executable()
	if err != nil {
		return runResult{}, err
	}
	mcpServers, stopMCP, err := startMCPServers(spec.scenario, root, self)
	if err != nil {
		return runResult{}, err
	}
	defer stopMCP()
	cache, err := cacheDir()
	if err != nil {
		return runResult{}, err
	}
	zod, err := toolDir(cache, "zod")
	if err != nil {
		return runResult{}, err
	}
	run := driverRun{
		Scenario: spec.scenarioPath, SDK: filepath.Join(spec.versionDir, "sdk", "sdk.mjs"), Executable: claudePath,
		Cwd: work, Out: filepath.Join(root, "driver"), Processes: filepath.Join(root, "tap"), API: api.URL, MCPServers: mcpServers, Isolation: isolationKeys(), Zod: zod,
	}
	runFile := filepath.Join(root, "run.json")
	if err := writeJSON(runFile, run); err != nil {
		return runResult{}, err
	}
	path, err := basePath()
	if err != nil {
		return runResult{}, err
	}
	env := baseEnv(root, api.URL, proxy.addr, path)
	if spec.accounts != nil {
		env = accountsEnv(env)
	}
	base, err := parentEnv(append(familyEnv(spec.scenario.Family(), env), spec.extraEnv...), spec.scenario.ParentEnv)
	if err != nil {
		return runResult{}, err
	}
	if spec.sdkEntrypoint {
		base = launchenv.Without(base, "CLAUDE_CODE_ENTRYPOINT")
	}
	driverLog, err := os.Create(filepath.Join(root, "driver.log"))
	if err != nil {
		return runResult{}, err
	}
	defer driverLog.Close()
	node, err := driverCommand(spec, self, runFile)
	if err != nil {
		return runResult{}, err
	}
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
	tokens := 0
	if spec.accounts != nil {
		var stopped error
		if tokens, stopped = accountsOutcome(filepath.Join(root, "tap"), spec.accounts.tokenTripwire); stopped != nil {
			return runResult{tokens: tokens}, fmt.Errorf("%w; driver log: %s", stopped, filepath.Join(root, "driver.log"))
		}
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
	if spec.accounts == nil {
		rec.API = model.Requests(func(body []byte) []byte { return []byte(mask(portable(string(body)))) })
	}
	rec.Meta.DurationMS = float64(duration.Milliseconds())
	rec = sdkparity.MaskRunIDs(sdkparity.Portable(rec, root, fakeclaudeapi.APIKey), ids)
	return runResult{recording: sdkparity.Scrub(rec), duration: duration, refused: refused, tokens: tokens}, nil
}

// driverCommand is the caller the run drives the CLI with: the reference's node driver, or this binary's port-driver.
func driverCommand(spec runSpec, self, runFile string) (*exec.Cmd, error) {
	if spec.port {
		return exec.Command(self, portDriverCommand, runFile), nil
	}
	nodePath, err := nodeBinary()
	if err != nil {
		return nil, err
	}
	return exec.Command(nodePath, filepath.Join(repoRoot(), "scripts", "sdk-parity", "node", "driver.mjs"), runFile), nil
}

// linkClaude puts the claude the reference spawns in the run's bin folder: the tap in front of the pinned CLI, or a
// stand-in that writes its own process log.
func linkClaude(spec runSpec) (string, error) {
	bin := filepath.Join(spec.root, "bin")
	claude := filepath.Join(bin, "claude")
	out := filepath.Join(spec.root, "tap")
	if spec.standIn == nil {
		self, err := os.Executable()
		if err != nil {
			return "", err
		}
		if err := os.Symlink(self, claude); err != nil {
			return "", err
		}
		cli := spec.cli
		if cli == "" {
			cli = filepath.Join(spec.versionDir, "cli", "claude")
		}
		config := tapConfig{CLI: cli, Out: out}
		if spec.accounts != nil {
			config.Accounts = &accountsTap{TokenTripwire: spec.accounts.tokenTripwire}
		}
		return claude, writeJSON(filepath.Join(bin, "tap.json"), config)
	}
	if err := os.Symlink(spec.standIn.fakeagent, claude); err != nil {
		return "", err
	}
	return claude, fakeagent.WriteClaudeStream(bin, fakeagent.ClaudeStream{Scenario: spec.scenarioPath, Recording: spec.standIn.recording, Out: out})
}

// buildFakeagent builds the stand-ins' executable into dir once per command.
func buildFakeagent(dir string) (string, error) {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	bin := filepath.Join(dir, "fakeagent")
	build := exec.Command("go", "build", "-o", bin, "./scripts/fakeagent")
	build.Dir = repoRoot()
	if out, err := build.CombinedOutput(); err != nil {
		return "", fmt.Errorf("go build ./scripts/fakeagent: %w\n%s", err, out)
	}
	return bin, nil
}

type interrupted struct{ signal syscall.Signal }

func (i interrupted) Error() string { return "interrupted by " + sdkparity.SignalName(i.signal) }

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
	spawns, wires, err := sdkparity.ReadProcessLogs(filepath.Join(spec.root, "tap"))
	if err != nil {
		return rec, err
	}
	for _, s := range spawns {
		rec.Spawns = append(rec.Spawns, sdkparity.Spawn{Argv: s.Argv[1:], Env: sdkparity.EnvDelta(base, s.Env), Cwd: s.Cwd})
	}
	rec.Wire = sdkparity.MergeWire(spawns, wires)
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
