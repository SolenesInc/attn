package main

import (
	"bufio"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/sdkparity"
)

// A fixtureSpec names control requests the reference never sends, for an attn addition: the CLI starts as it did in
// the base recording, reads the base's initialize line, then each frame of Send, one after the other answer.
type fixtureSpec struct {
	Base string            `json:"base"`
	Send []json.RawMessage `json:"send"`
}

func fixtureCommand(args []string) error {
	flags := flag.NewFlagSet("fixture", flag.ContinueOnError)
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() == 0 {
		return errors.New("usage: sdk-parity fixture family/name ...")
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	f, versionDir, err := requireFetched(p)
	if err != nil {
		return err
	}
	batch := filepath.Join(runsDir(), "fixture-"+time.Now().Format("20060102-150405"))
	for _, name := range flags.Args() {
		if err := recordFixture(name, f, versionDir, batch); err != nil {
			return fmt.Errorf("%s: %w", name, err)
		}
	}
	return nil
}

func readFixtureSpec(path string) (fixtureSpec, []byte, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return fixtureSpec{}, nil, err
	}
	var spec fixtureSpec
	if err := strictJSON(data, &spec); err != nil {
		return spec, nil, fmt.Errorf("%s: %w", path, err)
	}
	if spec.Base == "" || len(spec.Send) == 0 {
		return spec, nil, fmt.Errorf("%s: a fixture names its base recording and the frames it sends", path)
	}
	for i, frame := range spec.Send {
		if requestID(frame) == "" || sdkparity.FrameKind(frame) == "" || !strings.HasPrefix(sdkparity.FrameKind(frame), "control_request/") {
			return spec, nil, fmt.Errorf("%s: send[%d] is a control_request with a request_id", path, i)
		}
	}
	return spec, data, nil
}

func strictJSON(data []byte, into any) error {
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.DisallowUnknownFields()
	return dec.Decode(into)
}

func requestID(frame json.RawMessage) string {
	var f struct {
		RequestID string `json:"request_id"`
		Response  struct {
			RequestID string `json:"request_id"`
		} `json:"response"`
	}
	if json.Unmarshal(frame, &f) != nil {
		return ""
	}
	if f.RequestID != "" {
		return f.RequestID
	}
	return f.Response.RequestID
}

func recordFixture(name string, f fetched, versionDir, batch string) error {
	spec, data, err := readFixtureSpec(filepath.Join(corpusDir(), "fixtures", filepath.FromSlash(name)+".json"))
	if err != nil {
		return err
	}
	base, err := sdkparity.ReadRecording(os.DirFS(filepath.Join(corpusDir(), "recordings", filepath.FromSlash(spec.Base))), ".")
	if err != nil {
		return fmt.Errorf("base %s: %w", spec.Base, err)
	}
	if base.Meta.CLI != f.CLI || len(base.Spawns) != 1 {
		return fmt.Errorf("base %s is one CLI process recorded on CLI %s; it has %d on CLI %s", spec.Base, f.CLI, len(base.Spawns), base.Meta.CLI)
	}
	stdin := base.Lines(sdkparity.DirIn)
	if len(stdin) == 0 || sdkparity.FrameKind(stdin[0]) != "control_request/initialize" {
		return fmt.Errorf("base %s does not start with an initialize request", spec.Base)
	}
	sum := sha256.Sum256(data)
	var first sdkparity.Recording
	var longest time.Duration
	for i := range recordRuns {
		root := filepath.Join(batch, filepath.FromSlash(name), fmt.Sprintf("fixture-%d", i))
		rec, duration, refused, err := runFixture(spec, base.Spawns[0], stdin[0], f, versionDir, root)
		if err != nil {
			return fmt.Errorf("run %d: %w", i, err)
		}
		if len(refused) > 0 {
			return fmt.Errorf("run %d tried to reach %s; see %s", i, strings.Join(refused, ", "), filepath.Join(root, "refused-hosts.log"))
		}
		fmt.Printf("%s: run %d: %d ms, %d stdin lines, %d stdout lines, %d api requests, refused hosts: none (%s)\n",
			name, i, duration.Milliseconds(), len(rec.Lines(sdkparity.DirIn)), len(rec.Lines(sdkparity.DirOut)), len(rec.API), root)
		longest = max(longest, duration)
		if i == 0 {
			first = rec
			continue
		}
		if diffs := sdkparity.Diff(name, sdkparity.Normalize(first), sdkparity.Normalize(rec), sdkparity.Live, stableAcrossRuns()); len(diffs) > 0 {
			var text []string
			for _, d := range diffs {
				text = append(text, d.String())
			}
			return fmt.Errorf("run %d differs from run 0 after normalization:\n%s", i, strings.Join(text, "\n"))
		}
	}
	first.Meta = sdkparity.Meta{
		Scenario: name, ScenarioSHA256: hex.EncodeToString(sum[:]), SDK: f.SDK, CLI: f.CLI, Platform: runtime.GOOS + "-" + runtime.GOARCH,
		DurationMS: float64(longest.Milliseconds()), IdenticalRuns: recordRuns,
	}
	out := filepath.Join(corpusDir(), "fixtures", filepath.FromSlash(name))
	if err := os.RemoveAll(out); err != nil {
		return err
	}
	if err := first.Write(out); err != nil {
		return err
	}
	fmt.Printf("%s: %d identical runs; recorded to %s\n", name, recordRuns, out)
	return nil
}

// runFixture starts the pinned CLI through the tap with the base's argv and environment and writes it the base's
// initialize line and then each frame the fixture sends, each once the one before it is answered.
func runFixture(spec fixtureSpec, spawn sdkparity.Spawn, initialize json.RawMessage, f fetched, versionDir, root string) (sdkparity.Recording, time.Duration, []string, error) {
	for _, dir := range []string{"home/.claude", "home/.anthropic", "work", "bin", "tap"} {
		if err := os.MkdirAll(filepath.Join(root, dir), 0o755); err != nil {
			return sdkparity.Recording{}, 0, nil, err
		}
	}
	work := filepath.Join(root, "work")
	if err := fakeclaudeapi.WriteClaudeConfigFor(f.CLI, filepath.Join(root, "home", ".claude"), work); err != nil {
		return sdkparity.Recording{}, 0, nil, err
	}
	model := fakeclaudeapi.New()
	model.RecordRequests()
	api := httptest.NewServer(model)
	defer api.Close()
	refusedLog := filepath.Join(root, "refused-hosts.log")
	proxy, err := startRefusingProxy(refusedLog)
	if err != nil {
		return sdkparity.Recording{}, 0, nil, err
	}
	defer proxy.Close()
	claude, err := linkClaude(runSpec{root: root, versionDir: versionDir})
	if err != nil {
		return sdkparity.Recording{}, 0, nil, err
	}
	path, err := basePath()
	if err != nil {
		return sdkparity.Recording{}, 0, nil, err
	}
	base := baseEnv(root, api.URL, proxy.addr, path)
	unportable := func(s string) string { return strings.ReplaceAll(s, "<root>", root) }
	cmd := exec.Command(claude, spawn.Argv...)
	cmd.Dir = unportable(spawn.Cwd)
	cmd.Env = applyEnvDelta(base, spawn.Env, unportable)
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	stdinPipe, err := cmd.StdinPipe()
	if err != nil {
		return sdkparity.Recording{}, 0, nil, err
	}
	stdoutPipe, err := cmd.StdoutPipe()
	if err != nil {
		return sdkparity.Recording{}, 0, nil, err
	}
	started := time.Now()
	if err := cmd.Start(); err != nil {
		return sdkparity.Recording{}, 0, nil, err
	}
	tripwire := time.AfterFunc(firstRecordingTripwire, func() {
		for _, pgid := range append(tapGroups(filepath.Join(root, "tap")), cmd.Process.Pid) {
			_ = syscall.Kill(-pgid, syscall.SIGKILL)
		}
	})
	defer tripwire.Stop()
	stdout := bufio.NewReaderSize(stdoutPipe, 1<<20)
	frames := append([]json.RawMessage{json.RawMessage(unportable(string(initialize)))}, spec.Send...)
	var runErr error
	for _, frame := range frames {
		if runErr = writeAndAwaitAnswer(stdinPipe, stdout, frame); runErr != nil {
			break
		}
	}
	stdinPipe.Close()
	_, _ = io.Copy(io.Discard, stdout)
	runErr = errors.Join(runErr, cmd.Wait(), awaitTaps(filepath.Join(root, "tap")))
	duration := time.Since(started)
	for _, pgid := range tapGroups(filepath.Join(root, "tap")) {
		runErr = errors.Join(runErr, endGroup(pgid))
	}
	if runErr != nil {
		return sdkparity.Recording{}, 0, nil, fmt.Errorf("%w; see %s", runErr, root)
	}
	refused, err := refusedHosts(refusedLog)
	if err != nil {
		return sdkparity.Recording{}, 0, nil, err
	}
	spawns, wires, err := sdkparity.ReadProcessLogs(filepath.Join(root, "tap"))
	if err != nil {
		return sdkparity.Recording{}, 0, nil, err
	}
	var rec sdkparity.Recording
	for _, s := range spawns {
		rec.Spawns = append(rec.Spawns, sdkparity.Spawn{Argv: s.Argv[1:], Env: sdkparity.EnvDelta(base, s.Env), Cwd: s.Cwd})
	}
	rec.Wire = sdkparity.MergeWire(spawns, wires)
	portable := sdkparity.PortableText(root, fakeclaudeapi.APIKey)
	ids := sdkparity.RunIDs(rec)
	mask := sdkparity.MaskRunIDsText(ids)
	rec.API = model.Requests(func(body []byte) []byte { return []byte(mask(portable(string(body)))) })
	rec = sdkparity.MaskRunIDs(sdkparity.Portable(rec, root, fakeclaudeapi.APIKey), ids)
	return sdkparity.Scrub(rec), duration, refused, nil
}

func writeAndAwaitAnswer(stdin io.Writer, stdout *bufio.Reader, frame json.RawMessage) error {
	var line bytes.Buffer
	if err := json.Compact(&line, frame); err != nil {
		return err
	}
	if _, err := stdin.Write(append(line.Bytes(), '\n')); err != nil {
		return err
	}
	id := requestID(frame)
	for {
		line, err := stdout.ReadBytes('\n')
		if sdkparity.FrameKind(line) != "" && strings.HasPrefix(sdkparity.FrameKind(line), "control_response") && requestID(line) == id {
			return nil
		}
		if err != nil {
			return fmt.Errorf("the CLI ended its output before it answered request %s: %w", id, err)
		}
	}
}

// applyEnvDelta is EnvDelta's inverse: base with the +K=V, ~K=V and -K operations applied.
func applyEnvDelta(base, delta []string, unportable func(string) string) []string {
	vars := map[string]string{}
	var order []string
	for _, e := range base {
		k, v, _ := strings.Cut(e, "=")
		vars[k] = v
		order = append(order, k)
	}
	for _, op := range delta {
		k, v, _ := strings.Cut(op[1:], "=")
		switch op[0] {
		case '+', '~':
			if _, ok := vars[k]; !ok {
				order = append(order, k)
			}
			vars[k] = unportable(v)
		case '-':
			delete(vars, k)
		}
	}
	var env []string
	for _, k := range order {
		if v, ok := vars[k]; ok {
			env = append(env, k+"="+v)
		}
	}
	return env
}
