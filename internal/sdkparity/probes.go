package sdkparity

import (
	"bytes"
	"encoding/json"
	"fmt"
	"sort"
	"strings"
)

// The rule probes pin down runtime rules one scenario per row cannot: where a run ends after each stdout kind, how
// the SDK answers each control request the CLI may send it, and how it reads lines that are not ordinary frames. They
// are generated from the manifest, so a row a bump adds gets its probe without anyone writing one.
const (
	probePrefix    = "probe-"
	probeSession   = "00000000-0000-4000-8000-000000000001"
	probeStateEnum = "enum:SDKSessionStateChangedMessage.state="
)

// IsProbe reports whether a scenario name, <family>/<name>, is a rule probe, which sdk-parity probes writes.
func IsProbe(name string) bool {
	_, base, _ := strings.Cut(name, "/")
	return strings.HasPrefix(base, probePrefix)
}

// RuleProbes returns each rule probe the manifest calls for, by <family>/<name>, as scenario JSON. examples holds
// the smallest frame or request each manifest row's sdk.d.ts declaration admits, by row; a row without one gets a
// frame of its kind alone. An answer probe goes to the family whose classification line holds its row.
func RuleProbes(m Manifest, c Classification, examples map[string]json.RawMessage) (map[string][]byte, error) {
	probes := map[string][]byte{}
	add := func(family, name string, sc probeScenario) error {
		data, err := sc.encode()
		if err != nil {
			return fmt.Errorf("%s/%s: %w", family, name, err)
		}
		probes[family+"/"+probePrefix+name] = data
		return nil
	}
	for _, row := range m.Rows {
		var err error
		switch kind, ok := stdoutKindOf(row.ID); {
		case ok:
			err = add("frames", probeSlug(row.ID), runEndProbe(row.ID, kind, examples[row.ID]))
		case strings.HasPrefix(row.ID, probeStateEnum):
			err = add("frames", probeSlug(row.ID), runEndStateProbe(strings.TrimPrefix(row.ID, probeStateEnum)))
		default:
			subtype, ok := inboundSubtypeOf(row.ID)
			if !ok {
				continue
			}
			line, classified := c.Rows[row.ID]
			if !classified {
				return nil, fmt.Errorf("%s has no classification line, so its answer probe has no family; classify it first", row.ID)
			}
			err = add(line.Family, probeSlug(row.ID), answerProbe(row.ID, subtype, examples[row.ID]))
		}
		if err != nil {
			return nil, err
		}
	}
	for name, sc := range handProbes(examples) {
		if err := add("frames", name, sc); err != nil {
			return nil, err
		}
	}
	for _, j := range jsonEdgeCases {
		if err := add("frames", "json-"+j.name, jsonProbe(j.line)); err != nil {
			return nil, err
		}
	}
	return probes, nil
}

// ProbeNames lists the rule probes the manifest calls for, sorted.
func ProbeNames(m Manifest, c Classification) ([]string, error) {
	probes, err := RuleProbes(m, c, nil)
	if err != nil {
		return nil, err
	}
	names := make([]string, 0, len(probes))
	for name := range probes {
		names = append(names, name)
	}
	sort.Strings(names)
	return names, nil
}

func stdoutKindOf(id string) (string, bool) {
	for _, prefix := range []string{"wire.stdout:", "capture.stdout:"} {
		if kind, ok := strings.CutPrefix(id, prefix); ok {
			return kind, true
		}
	}
	return "", false
}

func inboundSubtypeOf(id string) (string, bool) {
	for _, prefix := range []string{"wire.control_request:", "capture.control_inbound:"} {
		if subtype, ok := strings.CutPrefix(id, prefix); ok {
			return subtype, true
		}
	}
	return "", false
}

func probeSlug(id string) string {
	return strings.NewReplacer(":", "-", "/", "-", "=", "-").Replace(id)
}

type probeScenario struct {
	Callbacks probeCallbacks `json:"callbacks"`
	Queries   []probeQuery   `json:"queries"`
	CLI       []probeStep    `json:"cli"`
}

type probeCallbacks struct {
	CanUseTool []probeAnswer `json:"canUseTool"`
}

type probeAnswer struct {
	Answer json.RawMessage `json:"answer"`
}

type probeQuery struct {
	Prompt PromptKind       `json:"prompt"`
	Steps  []map[string]any `json:"steps"`
}

type probeStep map[string]any

func (sc probeScenario) encode() ([]byte, error) {
	var b bytes.Buffer
	enc := json.NewEncoder(&b)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	err := enc.Encode(sc)
	return b.Bytes(), err
}

// probeWriter builds one probe's cli script, giving each frame it writes its own uuid.
type probeWriter struct {
	steps []probeStep
	uuids int
	asks  int
}

func (w *probeWriter) step(action string, value any, declared string) {
	s := probeStep{action: value}
	if declared != "" {
		s["declared"] = declared
	}
	w.steps = append(w.steps, s)
}

func (w *probeWriter) frame(fields map[string]any) map[string]any {
	if _, ok := fields["uuid"]; ok {
		w.uuids++
		fields["uuid"] = fmt.Sprintf("00000000-0000-4000-8000-%012d", w.uuids+1)
	}
	if _, ok := fields["session_id"]; ok {
		fields["session_id"] = probeSession
	}
	return fields
}

func (w *probeWriter) start() {
	w.startQuiet()
	w.state("running")
}

// startQuiet starts a turn without the session_state_changed running the CLI writes as its turns start.
func (w *probeWriter) startQuiet() {
	w.step("expect", "control_request/initialize", "")
	w.step("answer", map[string]any{"type": "control_response", "response": map[string]any{"subtype": "success", "request_id": "", "response": map[string]any{}}}, "")
	w.step("expect", "user", "")
}

func (w *probeWriter) result() {
	w.step("emit", w.frame(map[string]any{
		"type": "result", "subtype": "success", "is_error": false, "result": "Noted.", "num_turns": 1,
		"duration_ms": 1, "duration_api_ms": 1, "stop_reason": "end_turn", "total_cost_usd": 0,
		"usage": map[string]any{"input_tokens": 1, "output_tokens": 1}, "permission_denials": []any{},
		"uuid": "", "session_id": "",
	}), "")
}

func (w *probeWriter) state(state string) {
	w.step("emit", w.frame(map[string]any{
		"type": "system", "subtype": "session_state_changed", "state": state, "sdk_host_only": true, "uuid": "", "session_id": "",
	}), "")
}

// askPermission writes a can_use_tool request, which the probe's canUseTool callback answers whenever the SDK passes
// it on, and reads the answer: stdin ending first ends the scripted CLI with exit 1.
func (w *probeWriter) askPermission(declared string) {
	w.asks++
	w.step("ask", map[string]any{"type": "control_request", "request": map[string]any{
		"subtype": "can_use_tool", "tool_name": "Bash", "input": map[string]any{"command": "true"},
		"tool_use_id": fmt.Sprintf("toolu_probe%d", w.asks),
	}}, declared)
	w.step("expect", "control_response", "")
}

func (w *probeWriter) end() {
	w.result()
	w.state("idle")
}

func probeOf(prompt PromptKind, steps []map[string]any, cli []probeStep, asks int) probeScenario {
	allow := json.RawMessage(`{"behavior": "allow", "updatedInput": "$input"}`)
	sc := probeScenario{Queries: []probeQuery{{Prompt: prompt, Steps: steps}}, CLI: cli}
	for range max(asks, 1) {
		sc.Callbacks.CanUseTool = append(sc.Callbacks.CanUseTool, probeAnswer{Answer: allow})
	}
	return sc
}

func stringPrompt() []map[string]any {
	return []map[string]any{{"send": "probe"}}
}

// runEndProbe shows what a frame of one stdout kind, written between a result and the idle that ends a run, does to
// the run. The query has a string prompt and a canUseTool callback, so the SDK ends stdin at the run's end, and the
// scripted CLI tells the three outcomes apart by asking permission twice: once after the frame, once after an idle.
// The frame ended the run when stdin ends before the first answer; it kept the run's result when stdin ends at the
// idle, before the second answer; it opened a new run when both are answered, and a second result and idle end it.
// A control_request frame is itself a permission ask.
func runEndProbe(row, kind string, example json.RawMessage) probeScenario {
	w := &probeWriter{}
	w.start()
	w.result()
	if kind == "control_request" {
		w.askPermission(row)
	} else {
		w.step("emit", w.frame(exampleFrame(kind, example)), row)
	}
	w.askPermission("")
	w.state("idle")
	w.askPermission("")
	w.end()
	return probeOf(PromptString, stringPrompt(), w.steps, w.asks)
}

// runEndStateProbe is runEndProbe for a session_state_changed frame of one state, as the CLI writes it.
func runEndStateProbe(state string) probeScenario {
	w := &probeWriter{}
	w.start()
	w.result()
	w.state(state)
	w.askPermission("")
	w.state("idle")
	w.askPermission("")
	w.end()
	return probeOf(PromptString, stringPrompt(), w.steps, w.asks)
}

func exampleFrame(kind string, example json.RawMessage) map[string]any {
	var fields map[string]any
	if json.Unmarshal(example, &fields) == nil && fields != nil {
		return fields
	}
	typ, subtype, hasSubtype := strings.Cut(kind, "/")
	fields = map[string]any{"type": typ, "uuid": "", "session_id": ""}
	if hasSubtype {
		fields["subtype"] = subtype
	}
	return fields
}

// answerProbe shows how the SDK answers one control request subtype from the CLI: an answer, an error, or silence.
// The scripted CLI asks it, then asks permission, which the SDK passes to the canUseTool callback, reads one answer
// and ends the run; it reads stdin to its end, so an answer the SDK writes before the session ends is recorded, and
// an ask with no answer by then is silent.
func answerProbe(row, subtype string, example json.RawMessage) probeScenario {
	var request map[string]any
	if json.Unmarshal(example, &request) != nil || request == nil {
		request = map[string]any{"subtype": subtype}
	}
	w := &probeWriter{}
	w.start()
	w.step("ask", map[string]any{"type": "control_request", "request": request}, row)
	if subtype == "can_use_tool" {
		w.asks++
	}
	w.askPermission("")
	w.end()
	return probeOf(PromptString, stringPrompt(), w.steps, w.asks)
}

// handProbes are the run-end cases the per-kind probes do not reach: a turn with no running state, a turn the CLI
// starts by itself after a run has ended, and an error result the CLI exits after, with no idle.
func handProbes(examples map[string]json.RawMessage) map[string]probeScenario {
	quiet := &probeWriter{}
	quiet.startQuiet()
	quiet.result()
	quiet.askPermission("")
	quiet.state("idle")
	quiet.askPermission("")
	quiet.end()

	turn := &probeWriter{}
	turn.start()
	turn.end()
	turn.step("emit", turn.frame(exampleFrame("system/task_notification", examples["wire.stdout:system/task_notification"])), "wire.stdout:system/task_notification")
	turn.state("running")
	turn.step("emit", turn.frame(exampleFrame("system/init", examples["wire.stdout:system/init"])), "wire.stdout:system/init")
	turn.step("emit", turn.frame(map[string]any{
		"type": "assistant", "parent_tool_use_id": nil, "uuid": "", "session_id": "",
		"message": map[string]any{
			"id": "msg_probe", "type": "message", "role": "assistant", "model": "claude-opus-5-5",
			"content":     []any{map[string]any{"type": "text", "text": "Noted."}},
			"stop_reason": nil, "stop_sequence": nil, "usage": map[string]any{"input_tokens": 1, "output_tokens": 1},
		},
	}), "")
	turn.end()
	selfStarted := probeOf(PromptStream, []map[string]any{
		{"send": "probe"}, {"await": "result"}, {"await": "result"}, {"end": "input"},
	}, turn.steps, 0)

	failed := &probeWriter{}
	failed.start()
	errorResult := failed.frame(exampleFrame("result/error_during_execution", examples["wire.stdout:result/error_during_execution"]))
	errorResult["is_error"] = true
	errorResult["errors"] = []any{"probe failure"}
	failed.step("emit", errorResult, "wire.stdout:result/error_during_execution")
	failed.step("exit", 1, "")

	return map[string]probeScenario{
		"run-end-without-running":   probeOf(PromptString, stringPrompt(), quiet.steps, quiet.asks),
		"run-end-self-started-turn": selfStarted,
		"run-end-error-result-exit": probeOf(PromptString, stringPrompt(), failed.steps, 0),
	}
}

// jsonEdgeCases are lines a CLI could write that are not ordinary frames, from text that is not JSON to JSON whose
// numbers, keys, strings, bytes or length a decoder may read differently. Each line is an emit_raw value.
var jsonEdgeCases = []struct {
	name string
	line any
}{
	{"not-json", `not json`},
	{"empty-line", ``},
	{"blank-line", `   `},
	{"array", `[]`},
	{"number", `42`},
	{"string", `"probe"`},
	{"null", `null`},
	{"boolean", `true`},
	{"object-without-type", `{}`},
	{"type-not-a-string", `{"type":42}`},
	{"trailing-text", `{"type":"keep_alive"} trailing`},
	{"two-frames-on-one-line", `{"type":"keep_alive"}{"type":"keep_alive"}`},
	{"carriage-return", informational(`"probe"`) + "\r"},
	{"integer-above-2-53", informational(`"probe","count":9007199254740993`)},
	{"number-out-of-range", informational(`"probe","count":1e400`)},
	{"negative-zero", informational(`"probe","count":-0`)},
	{"duplicate-key", informational(`"first","content":"second"`)},
	{"lone-surrogate", informational(`"\ud800"`)},
	{"escaped-unicode", informational(`"\u00e9\u2713\ud83d\ude00"`)},
	{"raw-unicode", informational(`"é✓😀"`)},
	{"nul-escape", informational(`"a\u0000b"`)},
	{"invalid-utf8-byte", []any{informationalHead + `"a`, map[string]string{"hex": "ff"}, `b"}`}},
	{"truncated-utf8-sequence", []any{informationalHead + `"a`, map[string]string{"hex": "e29c"}, `b"}`}},
	{"line-over-16-mib", []any{
		`{"type":"user","parent_tool_use_id":null,"uuid":"00000000-0000-4000-8000-000000000099","session_id":"` + probeSession + `","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_probe","content":"`,
		map[string]any{"repeat": "x", "times": 16 << 20},
		`"}]}}`,
	}},
}

const informationalHead = `{"type":"system","subtype":"informational","level":"info","uuid":"00000000-0000-4000-8000-000000000099","session_id":"` + probeSession + `","content":`

func informational(content string) string {
	return informationalHead + content + `}`
}

// jsonProbe writes one line through emit_raw, then a result and an idle, so the recording shows whether the SDK
// yielded the line, skipped it, or failed on it, and whether the query went on.
func jsonProbe(line any) probeScenario {
	w := &probeWriter{}
	w.start()
	w.step("emit_raw", line, "")
	w.end()
	return probeOf(PromptString, stringPrompt(), w.steps, 0)
}
