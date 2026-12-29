package main

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

type transcriptRun struct {
	SDK   string             `json:"sdk"`
	Now   string             `json:"now,omitempty"`
	Out   string             `json:"out"`
	Cases []placedTranscript `json:"cases"`
	paths []string
	want  []*sdkparity.TranscriptCase
	port  string
}

type placedTranscript struct {
	Call    string          `json:"call"`
	Options json.RawMessage `json:"options"`
	Source  string          `json:"source,omitempty"`
	Output  string          `json:"output,omitempty"`
	Refuse  []string        `json:"refuse,omitempty"`
	Lose    []string        `json:"lose,omitempty"`
	root    string
}

type transcriptReply struct {
	Result  json.RawMessage `json:"result"`
	Error   json.RawMessage `json:"error"`
	Created []struct {
		Folder  string    `json:"folder"`
		Name    string    `json:"name"`
		Content []byte    `json:"content"`
		Time    time.Time `json:"time"`
	} `json:"created"`
	Warnings []string `json:"warnings"`
}

// transcriptsCommand runs each case through the reference and through the port, writes the reference's answer into the
// case, and fails when the port's differs.
func transcriptsCommand(paths []string) error {
	p, err := readPin()
	if err != nil {
		return err
	}
	_, versionDir, err := fetchSDK(p.SDK)
	if err != nil {
		return err
	}
	if len(paths) == 0 {
		if paths, err = filepath.Glob(filepath.Join(corpusDir(), "transcripts", "*", "*.json")); err != nil {
			return err
		}
	}
	port, err := buildPortExample("transcript_call")
	if err != nil {
		return err
	}
	batch := filepath.Join(runsDir(), "transcripts-"+time.Now().Format("20060102-150405"))
	runs, err := groupTranscripts(paths)
	if err != nil {
		return err
	}
	differ := 0
	for i, run := range runs {
		run.SDK, run.port = filepath.Join(versionDir, "sdk", "sdk.mjs"), port
		n, err := run.record(filepath.Join(batch, strconv.Itoa(i)))
		if err != nil {
			return err
		}
		differ += n
	}
	if differ > 0 {
		return fmt.Errorf("the port differs from the reference in %d of %d transcript cases (%s)", differ, len(paths), batch)
	}
	fmt.Printf("transcripts: the port matches the reference in %d cases (%s)\n", len(paths), batch)
	return nil
}

type transcriptDiff struct {
	Case string
	Diff string
}

// compareTranscripts runs every committed transcript case supported on this host through the reference SDK at
// versionDir without modifying any corpus file and returns each case whose answer differs from its committed want.
func compareTranscripts(batch, versionDir string) ([]transcriptDiff, error) {
	paths, err := filepath.Glob(filepath.Join(corpusDir(), "transcripts", "*", "*.json"))
	if err != nil {
		return nil, err
	}
	var eligible []string
	for _, p := range paths {
		data, err := os.ReadFile(p)
		if err != nil {
			return nil, err
		}
		c, err := sdkparity.ReadTranscriptCase(data)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", p, err)
		}
		if len(c.Modes) > 0 && os.Geteuid() == 0 {
			continue
		}
		// The default macOS file system takes two such names for one file.
		if runtime.GOOS == "darwin" && c.NamesDifferOnlyInCase() {
			continue
		}
		eligible = append(eligible, p)
	}
	runs, err := groupTranscripts(eligible)
	if err != nil {
		return nil, err
	}
	var diffs []transcriptDiff
	for i, run := range runs {
		run.SDK = filepath.Join(versionDir, "sdk", "sdk.mjs")
		got, err := run.evaluate(filepath.Join(batch, "transcripts", strconv.Itoa(i)))
		if err != nil {
			return nil, err
		}
		for j, answer := range got {
			if d := run.want[j].Want.Difference(answer); d != "" {
				rel, _ := filepath.Rel(filepath.Join(corpusDir(), "transcripts"), run.paths[j])
				diffs = append(diffs, transcriptDiff{Case: strings.TrimSuffix(filepath.ToSlash(rel), ".json"), Diff: d})
			}
		}
	}
	slices.SortFunc(diffs, func(a, b transcriptDiff) int { return strings.Compare(a.Case, b.Case) })
	return diffs, nil
}

// upgradeTranscripts runs every committed transcript case through the reference SDK at versionDir and rewrites only
// the cases whose answer changed.
func upgradeTranscripts(batch, versionDir string) ([]string, error) {
	paths, err := filepath.Glob(filepath.Join(corpusDir(), "transcripts", "*", "*.json"))
	if err != nil {
		return nil, err
	}
	runs, err := groupTranscripts(paths)
	if err != nil {
		return nil, err
	}
	var changed []string
	for i, run := range runs {
		run.SDK = filepath.Join(versionDir, "sdk", "sdk.mjs")
		got, err := run.evaluate(filepath.Join(batch, "transcripts", strconv.Itoa(i)))
		if err != nil {
			return nil, err
		}
		for j, answer := range got {
			if run.want[j].Want.Difference(answer) == "" {
				continue
			}
			run.want[j].Want = answer
			encoded, err := run.want[j].Encode()
			if err != nil {
				return nil, err
			}
			if err := os.WriteFile(run.paths[j], encoded, 0o644); err != nil {
				return nil, err
			}
			rel, _ := filepath.Rel(filepath.Join(corpusDir(), "transcripts"), run.paths[j])
			changed = append(changed, strings.TrimSuffix(filepath.ToSlash(rel), ".json"))
		}
	}
	slices.Sort(changed)
	return changed, nil
}

func (run *transcriptRun) evaluate(dir string) ([]sdkparity.TranscriptAnswer, error) {
	for i, c := range run.want {
		root := filepath.Join(dir, "cases", strconv.Itoa(i))
		if err := os.MkdirAll(root, 0o755); err != nil {
			return nil, err
		}
		options, err := c.Place(root)
		if err != nil {
			return nil, err
		}
		placed := placedTranscript{Call: c.Call, Options: options, Refuse: c.Refuse, Lose: c.Lose, root: root}
		if c.Call == "copyTranscriptForFork" {
			placed.Source, placed.Output = filepath.Join(root, "source.jsonl"), filepath.Join(root, "output.jsonl")
			if err := os.WriteFile(placed.Source, c.Source, 0o600); err != nil {
				return nil, err
			}
		}
		run.Cases = append(run.Cases, placed)
	}
	run.Out = filepath.Join(dir, "answers.json")
	started := time.Now()
	if err := run.reference(dir); err != nil {
		return nil, err
	}
	for i, c := range run.want {
		if err := c.Unlock(run.Cases[i].root); err != nil {
			return nil, err
		}
	}
	data, err := os.ReadFile(run.Out)
	if err != nil {
		return nil, err
	}
	var replies []transcriptReply
	if err := json.Unmarshal(data, &replies); err != nil {
		return nil, err
	}
	if len(replies) != len(run.Cases) {
		return nil, fmt.Errorf("%s holds %d answers for %d cases", run.Out, len(replies), len(run.Cases))
	}
	answers := make([]sdkparity.TranscriptAnswer, len(replies))
	for i, reply := range replies {
		c, placed := run.want[i], run.Cases[i]
		ans, err := reply.answer(placed, started)
		if err != nil {
			return nil, err
		}
		if ans.Folders, err = c.MadeFolders(placed.root); err != nil {
			return nil, err
		}
		answers[i] = ans
	}
	return answers, nil
}

// groupTranscripts puts the cases one node process can run together: a process has one clock, one time zone and one
// config folder.
func groupTranscripts(paths []string) ([]*transcriptRun, error) {
	shared := &transcriptRun{}
	var runs []*transcriptRun
	for _, path := range paths {
		data, err := os.ReadFile(path)
		if err != nil {
			return nil, err
		}
		c, err := sdkparity.ReadTranscriptCase(data)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", path, err)
		}
		run := shared
		if c.Call == "readUsageStats" {
			run = &transcriptRun{Now: c.Now}
			runs = append(runs, run)
		}
		run.paths, run.want = append(run.paths, path), append(run.want, &c)
	}
	if len(shared.paths) > 0 {
		runs = append(runs, shared)
	}
	return runs, nil
}

func (run *transcriptRun) record(dir string) (differ int, err error) {
	for i, c := range run.want {
		root := filepath.Join(dir, "cases", strconv.Itoa(i))
		if err := os.MkdirAll(root, 0o755); err != nil {
			return 0, err
		}
		options, err := c.Place(root)
		if err != nil {
			return 0, err
		}
		placed := placedTranscript{Call: c.Call, Options: options, Refuse: c.Refuse, Lose: c.Lose, root: root}
		if c.Call == "copyTranscriptForFork" {
			placed.Source, placed.Output = filepath.Join(root, "source.jsonl"), filepath.Join(root, "output.jsonl")
			if err := os.WriteFile(placed.Source, c.Source, 0o600); err != nil {
				return 0, err
			}
		}
		run.Cases = append(run.Cases, placed)
	}
	run.Out = filepath.Join(dir, "answers.json")
	started := time.Now()
	if err := run.reference(dir); err != nil {
		return 0, err
	}
	for i, c := range run.want {
		if err := c.Unlock(run.Cases[i].root); err != nil {
			return 0, err
		}
	}
	data, err := os.ReadFile(run.Out)
	if err != nil {
		return 0, err
	}
	var replies []transcriptReply
	if err := json.Unmarshal(data, &replies); err != nil {
		return 0, err
	}
	if len(replies) != len(run.Cases) {
		return 0, fmt.Errorf("%s holds %d answers for %d cases", run.Out, len(replies), len(run.Cases))
	}
	for i, reply := range replies {
		c, placed := run.want[i], run.Cases[i]
		if c.Want, err = reply.answer(placed, started); err != nil {
			return 0, err
		}
		if c.Want.Folders, err = c.MadeFolders(placed.root); err != nil {
			return 0, err
		}
		portRoot := filepath.Join(dir, "port", strconv.Itoa(i))
		if err := os.MkdirAll(portRoot, 0o755); err != nil {
			return 0, err
		}
		got, err := portdriver.Transcript(run.port, *c, portRoot)
		if err != nil {
			return 0, fmt.Errorf("%s: %w", run.paths[i], err)
		}
		if d := c.Want.Difference(got); d != "" {
			fmt.Printf("%s: %s\n", run.paths[i], d)
			differ++
		}
		encoded, err := c.Encode()
		if err != nil {
			return 0, err
		}
		if err := os.WriteFile(run.paths[i], encoded, 0o644); err != nil {
			return 0, err
		}
	}
	return differ, nil
}

func (run *transcriptRun) reference(dir string) error {
	config := filepath.Join(dir, "home", ".claude")
	if run.want[0].Call == "readUsageStats" {
		config = run.Cases[0].root
	}
	if err := os.MkdirAll(config, 0o755); err != nil {
		return err
	}
	refusedLog := filepath.Join(dir, "refused-hosts.log")
	proxy, err := startRefusingProxy(refusedLog)
	if err != nil {
		return err
	}
	defer proxy.Close()
	path, err := basePath()
	if err != nil {
		return err
	}
	nodePath, err := nodeBinary()
	if err != nil {
		return err
	}
	runFile := filepath.Join(dir, "transcripts-run.json")
	if err := writeJSON(runFile, run); err != nil {
		return err
	}
	zone := run.want[0].TimeZone
	if zone == "" {
		zone = "UTC"
	}
	ctx, cancel := context.WithTimeout(context.Background(), sweepTripwire)
	defer cancel()
	node := exec.CommandContext(ctx, nodePath, filepath.Join(repoRoot(), "scripts", "sdk-parity", "node", "transcripts.mjs"), runFile)
	node.Env = slices.DeleteFunc(baseEnv(dir, "http://127.0.0.1:9", proxy.addr, path), func(kv string) bool { return strings.HasPrefix(kv, "CLAUDE_CONFIG_DIR=") })
	node.Env = append(node.Env, "CLAUDE_CONFIG_DIR="+config, "TZ="+zone)
	node.Dir = dir
	if out, err := node.CombinedOutput(); err != nil {
		return fmt.Errorf("the reference: %w\n%s", err, bytes.TrimSpace(out))
	}
	if refused, err := refusedHosts(refusedLog); err != nil || len(refused) > 0 {
		return fmt.Errorf("the reference tried to reach %v (%v)", refused, err)
	}
	return nil
}

func (r transcriptReply) answer(placed placedTranscript, started time.Time) (sdkparity.TranscriptAnswer, error) {
	portable := func(s string) string { return strings.ReplaceAll(s, placed.root, "<root>") }
	a := sdkparity.TranscriptAnswer{Result: r.Result, Error: r.Error}
	for _, f := range r.Created {
		created := sdkparity.CreatedFile{Folder: portable(f.Folder), Name: f.Name, Content: f.Content}
		if !f.Time.IsZero() {
			created.Time = sdkparity.GivenTime(f.Time, started)
		}
		a.Created = append(a.Created, created)
	}
	for _, w := range r.Warnings {
		a.Warnings = append(a.Warnings, portable(w))
	}
	if placed.Output == "" {
		return a, nil
	}
	output, err := os.ReadFile(placed.Output)
	a.Output = output
	return a, err
}
