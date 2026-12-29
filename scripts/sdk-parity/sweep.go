package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"iter"
	"maps"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
	"github.com/victorarias/attn/internal/sdkparity"
)

const sweepCLIName = "claude-sweep"

const sweepTripwire = 10 * time.Minute // 2311 cases ran in 32–62 s per order, 2347 in 24–25 s, on ai-sandbox, SDK 0.3.353

type sweepCase struct {
	ID      string          `json:"id"`
	Fields  []string        `json:"-"`
	Options json.RawMessage `json:"options"`
	refused bool
}

// sweepRun is what sweep.mjs reads.
type sweepRun struct {
	SDK        string   `json:"sdk"`
	Executable string   `json:"executable"`
	Missing    string   `json:"missing"`
	Tap        string   `json:"tap"`
	Cases      string   `json:"cases"`
	Out        string   `json:"out"`
	Prompt     string   `json:"prompt"`
	Isolation  []string `json:"isolation"`
}

type sweepResult struct {
	ID    string          `json:"id"`
	Error json.RawMessage `json:"error"`
	Procs []int           `json:"procs"`
}

// sweepLine is one case of corpus/sweep.jsonl: the options it gave query(), each CLI process the SDK started for it,
// what the SDK wrote to that process's stdin up to and with the first user line, and the error that ended it.
type sweepLine struct {
	Case    string            `json:"case"`
	Options json.RawMessage   `json:"options"`
	Spawns  []sweepSpawn      `json:"spawns"`
	Stdin   []json.RawMessage `json:"stdin"`
	Error   json.RawMessage   `json:"error"`
}

type sweepSpawn struct {
	Argv json.RawMessage `json:"argv"`
	Env  json.RawMessage `json:"env"`
	Cwd  string          `json:"cwd"`
}

func sweepCommand(args []string) error {
	if len(args) > 0 {
		return fmt.Errorf("sweep takes no arguments")
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	f, versionDir, err := fetchSDK(p.SDK)
	if err != nil {
		return err
	}
	m, err := loadManifest()
	if err != nil {
		return err
	}
	if err := checkGenerators(m); err != nil {
		return err
	}
	literals, err := optionsLiterals(versionDir)
	if err != nil {
		return err
	}
	cases, pairs := sweepCases()
	if err := checkSweepCoverage(literals, cases, pairs); err != nil {
		return err
	}
	batch := filepath.Join(runsDir(), "sweep-"+time.Now().Format("20060102-150405"))
	forward, err := runSweep(filepath.Join(batch, "forward"), f, versionDir, slices.All(cases))
	if err != nil {
		return err
	}
	if err := checkRefusals(cases, forward); err != nil {
		return err
	}
	if err := checkReaches(cases, forward); err != nil {
		return err
	}
	var out bytes.Buffer
	for _, c := range cases {
		out.Write(forward[c.ID])
		out.WriteByte('\n')
	}
	path := filepath.Join(corpusDir(), "sweep.jsonl")
	if err := os.WriteFile(path, out.Bytes(), 0o644); err != nil {
		return err
	}
	fmt.Printf("sweep: %d cases (%d fields, %d pairs); wrote %s (%s)\n", len(cases), len(sweepGenerators), pairs, path, batch)
	return nil
}

type sweepDiff struct {
	Case     string
	EnvDiff  bool
	WantLine string
	GotLine  string
}

// compareSweep runs the committed sweep cases in forward order against f (at versionDir) without writing to the
// repository, and returns each case whose normalized line differs from corpus/sweep.jsonl.
func compareSweep(batch string, f fetched, versionDir string) ([]sweepDiff, error) {
	committed, err := readCommittedSweep()
	if err != nil {
		return nil, err
	}
	cases, _ := sweepCases()
	got, err := runSweep(filepath.Join(batch, "sweep"), f, versionDir, slices.All(cases))
	if err != nil {
		return nil, err
	}
	var diffs []sweepDiff
	for _, c := range cases {
		want, ok := committed[c.ID]
		if !ok || !bytes.Equal(want, got[c.ID]) {
			diffs = append(diffs, sweepDiff{
				Case:     c.ID,
				EnvDiff:  ok && sweepEnvDiffers(want, got[c.ID]),
				WantLine: string(want),
				GotLine:  string(got[c.ID]),
			})
		}
	}
	return diffs, nil
}

func readCommittedSweep() (map[string][]byte, error) {
	file, err := os.Open(filepath.Join(corpusDir(), "sweep.jsonl"))
	if err != nil {
		return nil, err
	}
	defer file.Close()
	lines := map[string][]byte{}
	scanner := bufio.NewScanner(file)
	scanner.Buffer(make([]byte, 0, 1<<20), 16<<20)
	for scanner.Scan() {
		line := bytes.TrimSpace(scanner.Bytes())
		if len(line) == 0 {
			continue
		}
		var header struct {
			Case string `json:"case"`
		}
		if err := json.Unmarshal(line, &header); err != nil {
			return nil, err
		}
		lines[header.Case] = append([]byte(nil), line...)
	}
	return lines, scanner.Err()
}

func sweepEnvDiffers(want, got []byte) bool {
	var w, g sweepLine
	if json.Unmarshal(want, &w) != nil || json.Unmarshal(got, &g) != nil {
		return false
	}
	if len(w.Spawns) != len(g.Spawns) {
		return false
	}
	for i := range w.Spawns {
		if !bytes.Equal(w.Spawns[i].Env, g.Spawns[i].Env) {
			return true
		}
	}
	return false
}

func checkGenerators(m sdkparity.Manifest) error {
	var problems []string
	rows := map[string]bool{}
	for _, r := range m.Rows {
		if strings.HasPrefix(r.ID, "member:Options.") && !strings.Contains(strings.TrimPrefix(r.ID, "member:Options."), ".") {
			rows[r.ID] = true
			if _, ok := sweepGenerators[r.ID]; !ok {
				problems = append(problems, r.ID+" has no sweep generator")
			}
		}
	}
	for id, g := range sweepGenerators {
		if !rows[id] {
			problems = append(problems, id+" has a sweep generator but no manifest row")
		}
		if !slices.ContainsFunc(g.values, func(v sweepValue) bool { return !v.refused }) {
			problems = append(problems, id+" has no value the reference accepts")
		}
		for i, v := range g.values {
			if !json.Valid([]byte(v.json)) || v.with != "" && !json.Valid([]byte("{"+v.with+"}")) {
				problems = append(problems, fmt.Sprintf("%s value %d is not JSON: %s", id, i, v.json))
			}
		}
	}
	slices.Sort(problems)
	if len(problems) > 0 {
		return errors.New(strings.Join(problems, "\n"))
	}
	return nil
}

func fieldName(id string) string { return strings.TrimPrefix(id, "member:Options.") }

func caseOptions(fields []string, values []sweepValue) json.RawMessage {
	var b strings.Builder
	b.WriteByte('{')
	for i, f := range fields {
		if i > 0 {
			b.WriteByte(',')
		}
		name, _ := json.Marshal(fieldName(f))
		b.Write(name)
		b.WriteByte(':')
		b.WriteString(values[i].json)
		if values[i].with != "" {
			b.WriteByte(',')
			b.WriteString(values[i].with)
		}
	}
	b.WriteByte('}')
	return json.RawMessage(b.String())
}

// sweepCases is the baseline case with no options, one case per value of every field, then one case per pair of
// fields that reach argv, env or initialize, or that choose how another field gets there. A pair takes its fields'
// accepted values in turn; a pair with a delivery field takes each of that field's values, and a delivery field with
// the field it delivers takes every combination of their values.
func sweepCases() ([]sweepCase, int) {
	ids := slices.Sorted(maps.Keys(sweepGenerators))
	cases := []sweepCase{{ID: "baseline", Options: json.RawMessage("{}")}}
	for _, id := range ids {
		for i, v := range sweepGenerators[id].values {
			cases = append(cases, sweepCase{ID: fmt.Sprintf("%s#%d", fieldName(id), i), Fields: []string{id}, Options: caseOptions([]string{id}, []sweepValue{v}), refused: v.refused})
		}
	}
	var paired []string
	for _, id := range ids {
		if g := sweepGenerators[id]; slices.ContainsFunc(g.reaches, isPaired) || g.modifies != "" {
			paired = append(paired, id)
		}
	}
	next := map[string]int{}
	take := func(id string) sweepValue {
		accepted := acceptedValues(id)
		v := accepted[next[id]%len(accepted)]
		next[id]++
		return v
	}
	pairs := 0
	for i, a := range paired {
		for _, b := range paired[i+1:] {
			pairs++
			fields := []string{a, b}
			for k, values := range pairValues(a, b, take) {
				cases = append(cases, sweepCase{ID: fmt.Sprintf("%s+%s#%d", fieldName(a), fieldName(b), k), Fields: fields, Options: caseOptions(fields, values)})
			}
		}
	}
	return cases, pairs
}

func pairValues(a, b string, take func(string) sweepValue) [][]sweepValue {
	ga, gb := sweepGenerators[a], sweepGenerators[b]
	if ga.modifies == b || gb.modifies == a {
		var out [][]sweepValue
		for _, va := range acceptedValues(a) {
			for _, vb := range acceptedValues(b) {
				out = append(out, []sweepValue{va, vb})
			}
		}
		return out
	}
	n := 1
	for _, id := range []string{a, b} {
		if sweepGenerators[id].modifies != "" {
			n = max(n, len(acceptedValues(id)))
		}
	}
	out := make([][]sweepValue, n)
	for k := range n {
		out[k] = []sweepValue{take(a), take(b)}
	}
	return out
}

func acceptedValues(id string) []sweepValue {
	var out []sweepValue
	for _, v := range sweepGenerators[id].values {
		if !v.refused {
			out = append(out, v)
		}
	}
	return out
}

// sweepLiteral is what options-literals.mjs prints for one path into an Options value: the string literals its type
// gives that path. A step is a member name, "*" for every element of a list or value of a map, "{}" for the keys of a
// map, or "?<member>=<literal>" for the objects of a union whose member is that literal.
type sweepLiteral struct {
	Path   []string `json:"path"`
	Values []string `json:"values"`
}

// optionsLiterals asks options-literals.mjs for every string literal an Options value can carry and where.
func optionsLiterals(versionDir string) ([]sweepLiteral, error) {
	node, err := nodeBinary()
	if err != nil {
		return nil, err
	}
	cache, err := cacheDir()
	if err != nil {
		return nil, err
	}
	typescript, err := toolDir(cache, "typescript")
	if err != nil {
		return nil, err
	}
	cmd := exec.Command(node, filepath.Join(repoRoot(), "scripts", "sdk-parity", "node", "options-literals.mjs"), filepath.Join(versionDir, "sdk"), typescript)
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	out, err := cmd.Output()
	if err != nil {
		return nil, fmt.Errorf("options-literals.mjs: %w: %s", err, stderr.String())
	}
	var literals []sweepLiteral
	if err := json.Unmarshal(out, &literals); err != nil {
		return nil, err
	}
	return literals, nil
}

// checkSweepCoverage holds the cases to every string literal an Options value can carry, at every path
// options-literals.mjs finds for it, and to every pair sweepCases counted.
func checkSweepCoverage(literals []sweepLiteral, cases []sweepCase, pairs int) error {
	var options []any
	for _, c := range cases {
		var o any
		if err := json.Unmarshal(c.Options, &o); err != nil {
			return fmt.Errorf("%s: %w", c.ID, err)
		}
		options = append(options, o)
	}
	var problems []string
	for _, l := range literals {
		seen := map[string]bool{}
		for _, o := range options {
			for _, v := range readPath(o, l.Path) {
				seen[v] = true
			}
		}
		for _, v := range l.Values {
			if !seen[v] {
				problems = append(problems, fmt.Sprintf("%s value %q appears in no sweep case", strings.Join(l.Path, "/"), v))
			}
		}
	}
	together := map[[2]string]bool{}
	for _, c := range cases {
		if len(c.Fields) == 2 {
			together[[2]string{c.Fields[0], c.Fields[1]}] = true
		}
	}
	if len(together) != pairs {
		problems = append(problems, fmt.Sprintf("%d pairs of fields appear together, want %d", len(together), pairs))
	}
	if len(problems) > 0 {
		return errors.New(strings.Join(problems, "\n"))
	}
	return nil
}

// readPath reads the strings a JSON value holds at a path of sweepLiteral steps.
func readPath(v any, path []string) []string {
	if len(path) == 0 {
		if s, ok := v.(string); ok {
			return []string{s}
		}
		return nil
	}
	step, rest := path[0], path[1:]
	object, isObject := v.(map[string]any)
	var children []any
	switch {
	case step == "{}":
		if isObject {
			return slices.Sorted(maps.Keys(object))
		}
	case step == "*":
		if list, ok := v.([]any); ok {
			children = list
		}
		for _, k := range slices.Sorted(maps.Keys(object)) {
			children = append(children, object[k])
		}
	case strings.HasPrefix(step, "?"):
		member, literal, _ := strings.Cut(step[1:], "=")
		if isObject && object[member] == literal {
			children = append(children, v)
		}
	default:
		if c, ok := object[step]; ok {
			children = append(children, c)
		}
	}
	var out []string
	for _, c := range children {
		out = append(out, readPath(c, rest)...)
	}
	return out
}

// checkRefusals holds each generator to what it says: a value marked refused ends its own case with an error, and
// an accepted value does not.
func checkRefusals(cases []sweepCase, lines map[string][]byte) error {
	var problems []string
	for _, c := range cases {
		if len(c.Fields) != 1 {
			continue
		}
		var line sweepLine
		if err := json.Unmarshal(lines[c.ID], &line); err != nil {
			return err
		}
		failed := len(line.Error) > 0 && string(line.Error) != "null"
		switch {
		case c.refused && !failed:
			problems = append(problems, c.ID+": the generator marks this value refused, but the reference accepted it")
		case !c.refused && failed:
			problems = append(problems, fmt.Sprintf("%s: the reference refused this value alone (%s); mark it refused", c.ID, line.Error))
		}
	}
	if len(problems) > 0 {
		return errors.New(strings.Join(problems, "\n"))
	}
	return nil
}

// checkReaches holds each generator to the channels it names: the channels its accepted values change, each alone
// against the baseline case, are the ones it says it reaches.
func checkReaches(cases []sweepCase, lines map[string][]byte) error {
	baseline, err := sweepChannels(lines["baseline"])
	if err != nil {
		return err
	}
	observed := map[string][]string{}
	for _, c := range cases {
		if len(c.Fields) != 1 || c.refused {
			continue
		}
		got, err := sweepChannels(lines[c.ID])
		if err != nil {
			return fmt.Errorf("%s: %w", c.ID, err)
		}
		for ch, v := range got {
			if !bytes.Equal(v, baseline[ch]) && !slices.Contains(observed[c.Fields[0]], ch) {
				observed[c.Fields[0]] = append(observed[c.Fields[0]], ch)
			}
		}
	}
	var problems []string
	for _, id := range slices.Sorted(maps.Keys(sweepGenerators)) {
		want := slices.Sorted(slices.Values(sweepGenerators[id].reaches))
		got := slices.Sorted(slices.Values(observed[id]))
		if !slices.Equal(want, got) {
			problems = append(problems, fmt.Sprintf("%s says it reaches %v, but its values alone changed %v", id, want, got))
		}
	}
	if len(problems) > 0 {
		return errors.New(strings.Join(problems, "\n"))
	}
	return nil
}

// sweepChannels splits a case's line into the channels a value can reach, for a case that started one process.
func sweepChannels(line []byte) (map[string][]byte, error) {
	var l struct {
		Spawns []sweepSpawn `json:"spawns"`
		Stdin  []struct {
			Line struct {
				Type    string          `json:"type"`
				Request json.RawMessage `json:"request"`
			} `json:"line"`
		} `json:"stdin"`
	}
	if err := json.Unmarshal(line, &l); err != nil {
		return nil, err
	}
	if len(l.Spawns) != 1 {
		return nil, fmt.Errorf("the case started %d processes, want 1", len(l.Spawns))
	}
	cwd, _ := json.Marshal(l.Spawns[0].Cwd)
	ch := map[string][]byte{reachArgv: l.Spawns[0].Argv, reachEnv: l.Spawns[0].Env, reachCwd: cwd}
	var raw []json.RawMessage
	if err := json.Unmarshal(line, &struct {
		Stdin *[]json.RawMessage `json:"stdin"`
	}{&raw}); err != nil {
		return nil, err
	}
	for i, s := range l.Stdin {
		switch {
		case s.Line.Type == "control_request" && ch[reachInitialize] == nil:
			ch[reachInitialize] = s.Line.Request
		case s.Line.Type == "user":
			ch[reachUser] = raw[i]
		}
	}
	return ch, nil
}

func runSweep(root string, f fetched, versionDir string, order iter.Seq2[int, sweepCase]) (map[string][]byte, error) {
	tapDir := filepath.Join(root, "tap")
	work := filepath.Join(root, "work")
	for _, dir := range []string{"home/.claude", "home/.anthropic", "bin", "tap", "work/sub", "work/-dash"} {
		if err := os.MkdirAll(filepath.Join(root, dir), 0o755); err != nil {
			return nil, err
		}
	}
	if err := fakeclaudeapi.WriteClaudeConfigFor(f.CLI, filepath.Join(root, "home", ".claude"), work); err != nil {
		return nil, err
	}
	var ordered []sweepCase
	for _, c := range order {
		ordered = append(ordered, c)
	}
	casesFile := filepath.Join(root, "cases.json")
	if err := writeJSON(casesFile, ordered); err != nil {
		return nil, err
	}
	self, err := os.Executable()
	if err != nil {
		return nil, err
	}
	claude := filepath.Join(root, "bin", sweepCLIName)
	if err := os.Symlink(self, claude); err != nil {
		return nil, err
	}
	if err := writeJSON(filepath.Join(root, "bin", "sweep-cli.json"), sweepCLIConfig{Out: tapDir, Version: f.CLI}); err != nil {
		return nil, err
	}
	api := httptest.NewServer(fakeclaudeapi.New())
	defer api.Close()
	refusedLog := filepath.Join(root, "refused-hosts.log")
	proxy, err := startRefusingProxy(refusedLog)
	if err != nil {
		return nil, err
	}
	defer proxy.Close()
	run := sweepRun{
		SDK: filepath.Join(versionDir, "sdk", "sdk.mjs"), Executable: claude, Missing: filepath.Join(root, "bin", "missing-claude"),
		Tap: tapDir, Cases: casesFile, Out: filepath.Join(root, "results.json"), Prompt: sweepPrompt, Isolation: isolationKeys(),
	}
	runFile := filepath.Join(root, "sweep-run.json")
	if err := writeJSON(runFile, run); err != nil {
		return nil, err
	}
	path, err := basePath()
	if err != nil {
		return nil, err
	}
	base := baseEnv(root, api.URL, proxy.addr, path)
	nodePath, err := nodeBinary()
	if err != nil {
		return nil, err
	}
	logFile, err := os.Create(filepath.Join(root, "sweep.log"))
	if err != nil {
		return nil, err
	}
	defer logFile.Close()
	node := exec.Command(nodePath, filepath.Join(repoRoot(), "scripts", "sdk-parity", "node", "sweep.mjs"), runFile)
	node.Env = base
	node.Dir = work
	node.Stdout, node.Stderr = logFile, logFile
	node.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	started := time.Now()
	if err := node.Start(); err != nil {
		return nil, err
	}
	finished := make(chan error, 1)
	go func() {
		err := node.Wait()
		finished <- errors.Join(err, sdkparity.AwaitProcessLogs(tapDir))
	}()
	var runErr error
	select {
	case runErr = <-finished:
	case <-time.After(sweepTripwire):
		runErr = fmt.Errorf("the sweep passed its tripwire of %s", sweepTripwire)
	}
	runErr = errors.Join(runErr, endGroup(node.Process.Pid))
	if runErr != nil {
		return nil, fmt.Errorf("%w; log: %s", runErr, filepath.Join(root, "sweep.log"))
	}
	fmt.Printf("sweep: %d cases in %s (%s)\n", len(ordered), time.Since(started).Round(time.Millisecond), root)
	refused, err := refusedHosts(refusedLog)
	if err != nil {
		return nil, err
	}
	if len(refused) > 0 {
		return nil, fmt.Errorf("the sweep tried to reach %s; see %s", strings.Join(refused, ", "), refusedLog)
	}
	var results []sweepResult
	data, err := os.ReadFile(run.Out)
	if err != nil {
		return nil, err
	}
	if err := json.Unmarshal(data, &results); err != nil {
		return nil, err
	}
	spawns, wires, err := sdkparity.ReadProcessLogs(tapDir)
	if err != nil {
		return nil, err
	}
	byID := map[string]sweepCase{}
	for _, c := range ordered {
		byID[c.ID] = c
	}
	lines := map[string][]byte{}
	for _, r := range results {
		rec := sdkparity.Recording{Meta: sdkparity.Meta{SDK: f.SDK}}
		for _, n := range r.Procs {
			rec.Spawns = append(rec.Spawns, sdkparity.Spawn{Argv: spawns[n].Argv[1:], Env: sdkparity.EnvDelta(base, spawns[n].Env), Cwd: spawns[n].Cwd})
			for _, e := range wires[n] {
				e.Proc = len(rec.Spawns) - 1
				rec.Wire = append(rec.Wire, e)
			}
		}
		if len(r.Error) > 0 && string(r.Error) != "null" {
			rec.Errors = []json.RawMessage{r.Error}
		}
		rec = sdkparity.Portable(rec, root, fakeclaudeapi.APIKey)
		ch := sdkparity.Normalize(rec)
		line := sweepLine{Case: r.ID, Options: byID[r.ID].Options, Error: json.RawMessage("null")}
		for i, s := range rec.Spawns {
			line.Spawns = append(line.Spawns, sweepSpawn{Argv: ch[sdkparity.ChannelArgv][i].Value, Env: ch[sdkparity.ChannelEnv][i].Value, Cwd: s.Cwd})
		}
		for _, item := range ch[sdkparity.ChannelStdin] {
			line.Stdin = append(line.Stdin, item.Value)
		}
		if errs := ch[sdkparity.ChannelErrors]; len(errs) > 0 {
			line.Error = errs[0].Value
		}
		encoded, err := json.Marshal(line)
		if err != nil {
			return nil, err
		}
		lines[r.ID] = encoded
	}
	if len(lines) != len(ordered) {
		return nil, fmt.Errorf("the sweep reported %d of %d cases; log: %s", len(lines), len(ordered), filepath.Join(root, "sweep.log"))
	}
	return lines, nil
}
