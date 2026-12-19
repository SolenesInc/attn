package sdkparity

import (
	"bufio"
	_ "embed"
	"encoding/json"
	"fmt"
	"path"
	"slices"
	"sort"
	"strconv"
	"strings"
	"testing"
)

type Tier int

const (
	Replay Tier = iota
	ChatReplay
	Live
	Accounts
)

func (t Tier) String() string {
	return [...]string{"replay", "chat-replay", "live", "accounts"}[t]
}

func (t Tier) Channels() []Channel {
	switch t {
	case Live:
		return AllChannels
	case ChatReplay:
		return []Channel{ChannelArgv, ChannelEnv, ChannelStdin, ChannelLifecycle}
	case Accounts:
		return []Channel{ChannelArgv, ChannelEnv, ChannelStdin, ChannelYielded, ChannelCalls}
	}
	return []Channel{ChannelArgv, ChannelEnv, ChannelStdin, ChannelLifecycle, ChannelStderr, ChannelYielded, ChannelCallbacks, ChannelCalls, ChannelErrors}
}

type Deviation struct {
	Name      string
	Scenarios string
	Channel   Channel
	What      string
	Recording string
	Reason    string
}

var deviationMechanisms = map[string]func(want, got []Item) ([]Item, []Item){
	"repeated-sigterm": func(want, got []Item) ([]Item, []Item) {
		return dropRepeatedSigterm(want), dropRepeatedSigterm(got)
	},
	"signal-after-exit": func(want, got []Item) ([]Item, []Item) {
		return want, dropSignalsAfterExit(got)
	},
	"message-text": func(want, got []Item) ([]Item, []Item) {
		return dropKey(want, "message"), dropKey(got, "message")
	},
}

//go:embed corpus/deviations.txt
var deviationsFile string

func Deviations() []Deviation {
	devs, err := ParseDeviations(deviationsFile)
	if err != nil {
		panic(err)
	}
	return devs
}

func ParseDeviations(text string) ([]Deviation, error) {
	var devs []Deviation
	scanner := bufio.NewScanner(strings.NewReader(text))
	for n := 1; scanner.Scan(); n++ {
		line := strings.TrimSpace(scanner.Text())
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		fields := strings.Fields(line)
		if len(fields) < 6 {
			return nil, fmt.Errorf("deviations.txt:%d: want <name> <scenario glob> <channel> <what differs> <recording|-> <reason>", n)
		}
		d := Deviation{Name: fields[0], Scenarios: fields[1], Channel: Channel(fields[2]), What: fields[3], Recording: fields[4], Reason: strings.Join(fields[5:], " ")}
		if _, err := path.Match(d.Scenarios, ""); err != nil {
			return nil, fmt.Errorf("deviations.txt:%d: scenario glob %q: %w", n, d.Scenarios, err)
		}
		if !slices.Contains(AllChannels, d.Channel) {
			return nil, fmt.Errorf("deviations.txt:%d: %s is not a channel", n, d.Channel)
		}
		if _, ok := deviationMechanisms[d.What]; !ok {
			return nil, fmt.Errorf("deviations.txt:%d: %s is not a known difference; known: %s", n, d.What, strings.Join(mechanismNames(), ", "))
		}
		if slices.ContainsFunc(devs, func(e Deviation) bool { return e.Name == d.Name }) {
			return nil, fmt.Errorf("deviations.txt:%d: %s is named twice", n, d.Name)
		}
		devs = append(devs, d)
	}
	return devs, scanner.Err()
}

func mechanismNames() []string {
	var names []string
	for name := range deviationMechanisms {
		names = append(names, name)
	}
	sort.Strings(names)
	return names
}

func (d Deviation) Applies(scenario string) bool {
	ok, _ := path.Match(d.Scenarios, scenario)
	return ok
}

type Difference struct {
	Channel Channel
	Thread  string
	Index   int
	Want    json.RawMessage
	Got     json.RawMessage
	Detail  string
}

func (d Difference) String() string {
	where := string(d.Channel)
	if d.Thread != "" {
		where += " (" + d.Thread + ")"
	}
	switch {
	case d.Want == nil:
		return fmt.Sprintf("%s #%d is extra\n  got  %s", where, d.Index+1, d.Got)
	case d.Got == nil:
		return fmt.Sprintf("%s #%d is missing\n  want %s", where, d.Index+1, d.Want)
	}
	return fmt.Sprintf("%s #%d differs\n  want %s\n  got  %s\n  first difference: %s", where, d.Index+1, d.Want, d.Got, d.Detail)
}

func Diff(scenario string, want, got Channels, tier Tier, devs []Deviation) []Difference {
	var diffs []Difference
	for _, c := range tier.Channels() {
		w, g := want[c], got[c]
		for _, d := range devs {
			if d.Channel == c && d.Applies(scenario) {
				w, g = deviationMechanisms[d.What](w, g)
			}
		}
		switch {
		case tier == Live && (c == ChannelStdout || c == ChannelYielded):
			for _, thread := range threads(w, g) {
				diffs = append(diffs, diffSequence(c, thread, inThread(w, thread), inThread(g, thread))...)
			}
		case tier == Accounts && c == ChannelYielded:
			for _, thread := range threads(w, g) {
				diffs = append(diffs, diffSequence(c, thread, kinds(inThread(w, thread)), kinds(inThread(g, thread)))...)
			}
		case tier == Live && c == ChannelAPI:
			for _, lane := range lanes(w, g) {
				diffs = append(diffs, diffSequence(c, "lane "+lane, sortedLane(w, lane), sortedLane(g, lane))...)
			}
		default:
			diffs = append(diffs, diffSequence(c, "", w, g)...)
		}
	}
	return diffs
}

func Compare(t testing.TB, want, got Recording, tier Tier) {
	t.Helper()
	scenario := want.Meta.Scenario
	if tier == Live {
		for _, side := range []struct {
			name string
			rec  Recording
		}{{"reference", want}, {"port", got}} {
			for _, d := range CheckYielded(side.rec) {
				t.Errorf("%s: %s yielded what its stdout does not hold: %s", scenario, side.name, d)
			}
		}
	}
	for _, d := range Diff(scenario, Normalize(want), Normalize(got), tier, Deviations()) {
		t.Errorf("%s: %s", scenario, d)
	}
}

var consumedTypes = []string{"control_request", "control_response", "control_cancel_request", "keep_alive", "transcript_mirror"}

// CheckYielded checks one run: what the caller was yielded is each CLI process's stdout lines that hold a JSON
// object or array, minus the frames the SDK consumes and a final line with no newline after it, in order, process
// after process, each read as JavaScript reads it. A process's frames may stop short, because a caller that ends a
// query with close or return is yielded nothing more while the CLI keeps writing; the yielded channel's comparison
// with the reference catches a tail cut short anywhere else. The consumed frames were measured on the first three
// recordings, the rest on the frames/probe-json-* probes and lifecycle/unterminated-final-line.
func CheckYielded(r Recording) []Difference {
	var procs []int
	passed := map[int][]json.RawMessage{}
	for _, e := range r.Wire {
		if e.Dir != DirOut || e.Line == nil || e.Unterminated || !passesToCaller(e.Line) {
			continue
		}
		if _, seen := passed[e.Proc]; !seen {
			procs = append(procs, e.Proc)
		}
		passed[e.Proc] = append(passed[e.Proc], canonicalLine(e.Line))
	}
	const thread = "stdout minus consumed frames"
	next := 0
	var firstUnyielded json.RawMessage
	for _, proc := range procs {
		frames := passed[proc]
		i := 0
		for i < len(frames) && next < len(r.Yielded) && string(frames[i]) == string(canonicalLine(r.Yielded[next])) {
			i++
			next++
		}
		if i < len(frames) && firstUnyielded == nil {
			firstUnyielded = frames[i]
		}
	}
	if next == len(r.Yielded) {
		return nil
	}
	got := canonicalLine(r.Yielded[next])
	if firstUnyielded == nil {
		return []Difference{{Channel: ChannelYielded, Thread: thread, Index: next, Got: got}}
	}
	return []Difference{{Channel: ChannelYielded, Thread: thread, Index: next, Want: firstUnyielded, Got: got, Detail: firstDifference(firstUnyielded, got)}}
}

func passesToCaller(line json.RawMessage) bool {
	v, err := decodeJSON(line)
	if err != nil {
		return false
	}
	switch v := v.(type) {
	case []any:
		return true
	case map[string]any:
		typ, _ := v["type"].(string)
		hostOnly, _ := v["sdk_host_only"].(bool)
		return !hostOnly && !slices.Contains(consumedTypes, typ)
	}
	return false
}

// canonicalLine is a line as the caller of the SDK holds it, encoded canonically: each number becomes the double
// JavaScript reads, with -0 as 0 and one out of range as null, as the driver's JSON.stringify writes them.
func canonicalLine(line json.RawMessage) json.RawMessage {
	v, err := decodeJSON(line)
	if err != nil {
		return line
	}
	return canonical(asJavaScriptNumbers(v))
}

func asJavaScriptNumbers(v any) any {
	switch v := v.(type) {
	case json.Number:
		f, err := strconv.ParseFloat(string(v), 64)
		switch {
		case err != nil:
			return nil
		case f == 0:
			return float64(0)
		}
		return f
	case []any:
		for i := range v {
			v[i] = asJavaScriptNumbers(v[i])
		}
	case map[string]any:
		for k := range v {
			v[k] = asJavaScriptNumbers(v[k])
		}
	}
	return v
}

func diffSequence(c Channel, thread string, want, got []Item) []Difference {
	for i := 0; i < max(len(want), len(got)); i++ {
		switch {
		case i >= len(want):
			return []Difference{{Channel: c, Thread: thread, Index: i, Got: got[i].Value}}
		case i >= len(got):
			return []Difference{{Channel: c, Thread: thread, Index: i, Want: want[i].Value}}
		case string(want[i].Value) != string(got[i].Value):
			return []Difference{{Channel: c, Thread: thread, Index: i, Want: want[i].Value, Got: got[i].Value, Detail: firstDifference(want[i].Value, got[i].Value)}}
		}
	}
	return nil
}

// accountsUnstableKinds are kinds that one reference run on the test account yielded and its paired reference run did
// not (CLI 2.1.353, 2026-12-19): system/thinking_tokens in turns/web-search, system/commands_changed in
// sessions/resume-reply.
var accountsUnstableKinds = []string{"system/thinking_tokens", "system/commands_changed"}

// kinds is the set of kinds a thread yielded. Two reference runs on the test account yielded rate_limit_event before
// and after the assistant message, and one or two assistant messages, as the model thought or not (turns/one-word-reply,
// permissions/bash-denied, 2026-12-19), so neither order nor count is compared.
func kinds(items []Item) []Item {
	var set []string
	for _, item := range items {
		if kind := FrameKind(item.Value); !slices.Contains(accountsUnstableKinds, kind) && !slices.Contains(set, kind) {
			set = append(set, kind)
		}
	}
	slices.Sort(set)
	out := make([]Item, len(set))
	for i, kind := range set {
		out[i] = Item{Value: mustJSON(kind)}
	}
	return out
}

func threads(want, got []Item) []string {
	var names []string
	for _, item := range append(slices.Clone(want), got...) {
		if !slices.Contains(names, item.Thread) {
			names = append(names, item.Thread)
		}
	}
	sort.Strings(names)
	return names
}

func inThread(items []Item, thread string) []Item {
	var out []Item
	for _, item := range items {
		if item.Thread == thread {
			out = append(out, item)
		}
	}
	return out
}

func laneOf(item Item) string {
	var summary struct {
		AnsweredBy string `json:"answered_by"`
	}
	_ = json.Unmarshal(item.Value, &summary)
	return summary.AnsweredBy
}

func lanes(want, got []Item) []string {
	var names []string
	for _, item := range append(slices.Clone(want), got...) {
		if lane := laneOf(item); !slices.Contains(names, lane) {
			names = append(names, lane)
		}
	}
	sort.Strings(names)
	return names
}

func sortedLane(items []Item, lane string) []Item {
	var out []Item
	for _, item := range items {
		if laneOf(item) == lane {
			out = append(out, item)
		}
	}
	sort.SliceStable(out, func(i, j int) bool { return string(out[i].Value) < string(out[j].Value) })
	return out
}

func firstDifference(want, got json.RawMessage) string {
	w, errW := decodeJSON(want)
	g, errG := decodeJSON(got)
	if errW != nil || errG != nil {
		return "the values differ"
	}
	if d := firstValueDifference(w, g, ""); d != "" {
		return d
	}
	return "the values differ"
}

func firstValueDifference(w, g any, at string) string {
	if at == "" {
		at = "."
	}
	switch w := w.(type) {
	case map[string]any:
		gm, ok := g.(map[string]any)
		if !ok {
			return at + " is not an object"
		}
		keys := make([]string, 0, len(w)+len(gm))
		for k := range w {
			keys = append(keys, k)
		}
		for k := range gm {
			if _, ok := w[k]; !ok {
				keys = append(keys, k)
			}
		}
		sort.Strings(keys)
		for _, k := range keys {
			next := strings.TrimSuffix(at, ".") + "." + k
			wv, inW := w[k]
			gv, inG := gm[k]
			switch {
			case !inG:
				return next + " is missing"
			case !inW:
				return next + " is extra"
			}
			if d := firstValueDifference(wv, gv, next); d != "" {
				return d
			}
		}
		return ""
	case []any:
		ga, ok := g.([]any)
		if !ok {
			return at + " is not an array"
		}
		for i := 0; i < min(len(w), len(ga)); i++ {
			if d := firstValueDifference(w[i], ga[i], fmt.Sprintf("%s[%d]", strings.TrimSuffix(at, "."), i)); d != "" {
				return d
			}
		}
		if len(w) != len(ga) {
			return fmt.Sprintf("%s has %d items, want %d", at, len(ga), len(w))
		}
		return ""
	}
	if string(mustJSON(w)) != string(mustJSON(g)) {
		return fmt.Sprintf("%s is %s, want %s", at, mustJSON(g), mustJSON(w))
	}
	return ""
}

func dropRepeatedSigterm(items []Item) []Item {
	const sigterm = DirSignal + " SIGTERM"
	last := map[int]string{}
	var out []Item
	for _, item := range items {
		proc, event := lifecycleEvent(item)
		if event == sigterm && last[proc] == sigterm {
			continue
		}
		last[proc] = event
		out = append(out, item)
	}
	return out
}

func dropSignalsAfterExit(items []Item) []Item {
	exited := map[int]bool{}
	var out []Item
	for _, item := range items {
		proc, event := lifecycleEvent(item)
		if exited[proc] && strings.HasPrefix(event, DirSignal+" ") {
			continue
		}
		exited[proc] = exited[proc] || strings.HasPrefix(event, DirExit)
		out = append(out, item)
	}
	return out
}

func dropKey(items []Item, key string) []Item {
	out := make([]Item, len(items))
	for i, item := range items {
		v, err := decodeJSON(item.Value)
		if m, ok := v.(map[string]any); err == nil && ok {
			delete(m, key)
			item.Value = canonical(m)
		}
		out[i] = item
	}
	return out
}
