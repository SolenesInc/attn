package sdkparity

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"unicode/utf8"

	"golang.org/x/text/encoding/unicode"
)

type Recording struct {
	Meta                              Meta
	Spawns                            []Spawn
	Wire                              []WireEvent
	Yielded, Callbacks, Calls, Errors []json.RawMessage
	API                               []json.RawMessage
}

type Meta struct {
	Scenario       string  `json:"scenario"`
	ScenarioSHA256 string  `json:"scenario_sha256"`
	SDK            string  `json:"sdk"`
	CLI            string  `json:"cli"`
	Platform       string  `json:"platform"`
	DurationMS     float64 `json:"duration_ms"`
	IdenticalRuns  int     `json:"identical_runs"`
}

type Spawn struct {
	Argv []string `json:"argv"`
	Env  []string `json:"env"`
	Cwd  string   `json:"cwd"`
}

type WireEvent struct {
	Seq          int             `json:"seq"`
	T            float64         `json:"t"`
	Proc         int             `json:"proc,omitempty"`
	Dir          string          `json:"dir"`
	Line         json.RawMessage `json:"line,omitempty"`
	Raw          *string         `json:"raw,omitempty"`
	Unterminated bool            `json:"unterminated,omitempty"`
	Signal       string          `json:"signal,omitempty"`
	Code         *int            `json:"code,omitempty"`
}

const (
	DirIn       = "in"
	DirOut      = "out"
	DirStdinEnd = "stdin_end"
	DirSignal   = "signal"
	DirDeath    = "death"
	DirExit     = "exit"
	DirStderr   = "stderr"
)

var channelFiles = []struct {
	name string
	get  func(*Recording) *[]json.RawMessage
}{
	{"yielded.jsonl", func(r *Recording) *[]json.RawMessage { return &r.Yielded }},
	{"callbacks.jsonl", func(r *Recording) *[]json.RawMessage { return &r.Callbacks }},
	{"calls.jsonl", func(r *Recording) *[]json.RawMessage { return &r.Calls }},
	{"errors.jsonl", func(r *Recording) *[]json.RawMessage { return &r.Errors }},
	{"api.jsonl", func(r *Recording) *[]json.RawMessage { return &r.API }},
}

func ReadRecording(fsys fs.FS, dir string) (Recording, error) {
	var r Recording
	if err := readJSONFile(fsys, path.Join(dir, "meta.json"), &r.Meta); err != nil {
		return r, err
	}
	if err := readJSONFile(fsys, path.Join(dir, "spawn.json"), &r.Spawns); err != nil {
		return r, err
	}
	wire, err := readJSONL(fsys, path.Join(dir, "wire.jsonl"))
	if err != nil {
		return r, err
	}
	for i, line := range wire {
		var e WireEvent
		if err := json.Unmarshal(line, &e); err != nil {
			return r, fmt.Errorf("%s/wire.jsonl:%d: %w", dir, i+1, err)
		}
		r.Wire = append(r.Wire, e)
	}
	for _, c := range channelFiles {
		lines, err := readJSONL(fsys, path.Join(dir, c.name))
		if err != nil {
			return r, err
		}
		*c.get(&r) = lines
	}
	return r, nil
}

func readJSONFile(fsys fs.FS, name string, into any) error {
	data, err := fs.ReadFile(fsys, name)
	if err != nil {
		return err
	}
	if err := json.Unmarshal(data, into); err != nil {
		return fmt.Errorf("%s: %w", name, err)
	}
	return nil
}

func readJSONL(fsys fs.FS, name string) ([]json.RawMessage, error) {
	data, err := fs.ReadFile(fsys, name)
	if err != nil {
		return nil, err
	}
	var lines []json.RawMessage
	scanner := bufio.NewScanner(bytes.NewReader(data))
	scanner.Buffer(make([]byte, 0, 1<<20), 1<<30)
	for n := 1; scanner.Scan(); n++ {
		line := bytes.TrimSpace(scanner.Bytes())
		if len(line) == 0 {
			continue
		}
		if !json.Valid(line) {
			return nil, fmt.Errorf("%s:%d: not JSON", name, n)
		}
		lines = append(lines, append(json.RawMessage(nil), line...))
	}
	return lines, scanner.Err()
}

func (r Recording) Write(dir string) error {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	meta, err := json.MarshalIndent(r.Meta, "", "  ")
	if err != nil {
		return err
	}
	spawns, err := json.MarshalIndent(r.Spawns, "", "  ")
	if err != nil {
		return err
	}
	files := map[string][]byte{"meta.json": append(meta, '\n'), "spawn.json": append(spawns, '\n')}
	var wire bytes.Buffer
	for i, e := range r.Wire {
		e.Seq = i + 1
		line, err := json.Marshal(e)
		if err != nil {
			return err
		}
		wire.Write(append(line, '\n'))
	}
	files["wire.jsonl"] = wire.Bytes()
	for _, c := range channelFiles {
		var buf bytes.Buffer
		for _, line := range *c.get(&r) {
			var compact bytes.Buffer
			if err := json.Compact(&compact, line); err != nil {
				return fmt.Errorf("%s: %w", c.name, err)
			}
			buf.Write(append(compact.Bytes(), '\n'))
		}
		files[c.name] = buf.Bytes()
	}
	for name, data := range files {
		if err := os.WriteFile(filepath.Join(dir, name), data, 0o644); err != nil {
			return err
		}
	}
	return nil
}

func (r Recording) Lines(dir string) []json.RawMessage {
	var lines []json.RawMessage
	for _, e := range r.Wire {
		if e.Dir == dir && e.Line != nil {
			lines = append(lines, e.Line)
		}
	}
	return lines
}

var loopbackPort = regexp.MustCompile(`(127\.0\.0\.1|localhost):\d+`)

const (
	RootPlaceholder     = "<root>"
	RootSlugPlaceholder = "<root-slug>"
	CLITempPlaceholder  = "<cli-temp>"
	SecretPlaceholder   = "<secret>"
)

func Portable(r Recording, root string, secrets ...string) Recording {
	return mapStrings(r, PortableText(root, secrets...))
}

const RunIDPlaceholder = "<run-id>"

var runIDKeys = []string{"task_id", "agent_id"}

// RunIDs returns the ids the CLI made up for this run's tasks and agents, which its own prose and
// file paths repeat.
func RunIDs(r Recording) []string {
	seen := map[string]bool{}
	visit := func(raw json.RawMessage) {
		v, err := decodeJSON(raw)
		if err != nil {
			return
		}
		walkKeyed(v, "", func(key, s string) {
			if s != "" && slices.Contains(runIDKeys, key) {
				seen[s] = true
			}
		})
	}
	for _, e := range r.Wire {
		if e.Dir == DirOut && e.Line != nil {
			visit(e.Line)
		}
	}
	for _, line := range r.Yielded {
		visit(line)
	}
	return slices.Sorted(maps.Keys(seen))
}

func walkKeyed(v any, key string, visit func(key, s string)) {
	switch v := v.(type) {
	case string:
		visit(key, v)
	case []any:
		for _, e := range v {
			walkKeyed(e, key, visit)
		}
	case map[string]any:
		for k, e := range v {
			walkKeyed(e, k, visit)
		}
	}
}

// MaskRunIDs replaces each of ids inside a longer string with RunIDPlaceholder, so prose and paths
// that repeat an id compare alike across runs. A string that is only an id stays, for
// Normalize to number.
func MaskRunIDs(r Recording, ids []string) Recording {
	mask := MaskRunIDsText(ids)
	return mapStrings(r, func(s string) string {
		if slices.Contains(ids, s) {
			return s
		}
		return mask(s)
	})
}

func MaskRunIDsText(ids []string) func(string) string {
	var pairs []string
	for _, id := range ids {
		pairs = append(pairs, id, RunIDPlaceholder)
	}
	return strings.NewReplacer(pairs...).Replace
}

// anthropicSecret is any key or token Anthropic gives, such as one a CLI got by itself.
var anthropicSecret = regexp.MustCompile(`sk-ant-[A-Za-z0-9_-]+`)

func PortableText(root string, secrets ...string) func(string) string {
	var pairs []string
	for _, form := range rootForms(root) {
		pairs = append(pairs, form, RootPlaceholder, slug(form), RootSlugPlaceholder)
	}
	for _, form := range rootForms(cliTempRoot()) {
		pairs = append(pairs, form, CLITempPlaceholder)
	}
	for _, s := range secrets {
		pairs = append(pairs, s, SecretPlaceholder)
	}
	replacer := strings.NewReplacer(pairs...)
	return func(s string) string {
		return loopbackPort.ReplaceAllString(anthropicSecret.ReplaceAllString(replacer.Replace(s), SecretPlaceholder), "$1:<port>")
	}
}

func cliTempRoot() string {
	return fmt.Sprintf("/tmp/claude-%d", os.Getuid())
}

func rootForms(root string) []string {
	forms := []string{root}
	if resolved, err := filepath.EvalSymlinks(root); err == nil && resolved != root {
		forms = append([]string{resolved}, forms...)
	}
	if strings.HasPrefix(root, "/private/") {
		forms = append(forms, strings.TrimPrefix(root, "/private"))
	}
	return forms
}

func slug(p string) string {
	return strings.Map(func(r rune) rune {
		if r >= 'a' && r <= 'z' || r >= 'A' && r <= 'Z' || r >= '0' && r <= '9' {
			return r
		}
		return '-'
	}, p)
}

func mapStrings(r Recording, f func(string) string) Recording {
	out := r
	out.Spawns = nil
	for _, s := range r.Spawns {
		sp := Spawn{Cwd: f(s.Cwd)}
		for _, a := range s.Argv {
			sp.Argv = append(sp.Argv, f(a))
		}
		for _, e := range s.Env {
			sp.Env = append(sp.Env, f(e))
		}
		out.Spawns = append(out.Spawns, sp)
	}
	out.Wire = nil
	for _, e := range r.Wire {
		if e.Line != nil {
			e.Line = mapJSON(e.Line, f)
		}
		if e.Raw != nil {
			raw := f(*e.Raw)
			e.Raw = &raw
		}
		out.Wire = append(out.Wire, e)
	}
	for _, c := range channelFiles {
		var mapped []json.RawMessage
		for _, line := range *c.get(&r) {
			mapped = append(mapped, mapJSON(line, f))
		}
		*c.get(&out) = mapped
	}
	return out
}

func mapJSON(raw json.RawMessage, f func(string) string) json.RawMessage {
	v, err := decodeJSON(raw)
	if err != nil {
		return raw
	}
	changed := false
	v = mapValue(v, func(s string) string {
		n := f(s)
		changed = changed || n != s
		return n
	})
	if !changed {
		return raw
	}
	return encodeJSON(v)
}

// decodeJSON reads invalid UTF-8 as node does, one U+FFFD per maximal invalid subpart where encoding/json puts one
// per byte; golang.org/x/text's decoder matched node 26's TextDecoder and StringDecoder on 20,000 random sequences.
func decodeJSON(raw []byte) (any, error) {
	if !utf8.Valid(raw) {
		text, err := unicode.UTF8.NewDecoder().Bytes(raw)
		if err != nil {
			return nil, err
		}
		raw = text
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	var v any
	if err := dec.Decode(&v); err != nil {
		return nil, err
	}
	return v, nil
}

func mustJSON(v any) json.RawMessage {
	encoded, err := json.Marshal(v)
	if err != nil {
		panic(err)
	}
	return encoded
}

func encodeJSON(v any) json.RawMessage {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(v); err != nil {
		panic(err)
	}
	return json.RawMessage(bytes.TrimSuffix(buf.Bytes(), []byte("\n")))
}

func mapValue(v any, f func(string) string) any {
	switch v := v.(type) {
	case string:
		return f(v)
	case []any:
		out := make([]any, len(v))
		for i, e := range v {
			out[i] = mapValue(e, f)
		}
		return out
	case map[string]any:
		out := make(map[string]any, len(v))
		for k, e := range v {
			out[f(k)] = mapValue(e, f)
		}
		return out
	}
	return v
}
