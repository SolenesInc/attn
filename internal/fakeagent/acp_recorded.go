package fakeagent

import (
	"embed"
	"encoding/json"
	"fmt"
	"io"
	"maps"
	"os"
	"path"
	"slices"
	"strings"
)

// The chat harnesses the fake plays a recorded journal for.
const (
	Agy = Harness("agy")
	Pi  = Harness("pi")
)

//go:embed journals/*.journal
var recordedJournals embed.FS

// recordedACPAgents are the harness commands the fake plays attn's own journal of a real agent for, by the name it
// runs under. A model switch the journal does not have next gets the efforts the agent offered on that model in its
// sweep, journals/<agent>.efforts.json. A prompt AgyHolds runs until the next prompt, which joins its turn: agy 1.5.25
// then answers the first with end_turn at once and the second when the turn ends.
var recordedACPAgents = map[string]string{"agy": "agy.journal", "antigravity": "agy.journal"}

// AgyHolds is the prompt whose turn a fake agy holds until the next prompt.
const AgyHolds = "hold for more"

func runRecordedACP(journal string) int {
	data, err := recordedJournals.ReadFile(path.Join("journals", journal))
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", journal, err)
		return 1
	}
	script, err := parseACPJournal(journal, data)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", journal, err)
		return 1
	}
	cfg, err := loadConfig(programDir())
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", journal, err)
		return 1
	}
	control, err := dialControl(cfg, nil)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", journal, err)
		return 1
	}
	a := &scriptedACP{control: control.start()}
	heard := func(line acpLine) {
		if read, ok := sessionRead(line); ok {
			a.tell(read)
		}
	}
	var held json.RawMessage
	switcher := sweepOf(strings.TrimSuffix(journal, ".journal")).switcher(script)
	resumed := resumeAnswer(script)
	return playACP(os.Stdin, os.Stdout, io.Discard, script, heard, func(l acpLine, matchesNext bool) ([]any, bool) {
		if l.Method == "session/prompt" {
			var p struct {
				SessionID string `json:"sessionId"`
				Prompt    []struct {
					Text string `json:"text"`
				} `json:"prompt"`
			}
			if json.Unmarshal(l.Params, &p) != nil || len(p.Prompt) != 1 {
				return nil, false
			}
			switch {
			case p.Prompt[0].Text == AgyHolds:
				heard(l)
				held = l.ID
				return []any{}, true
			case held != nil:
				heard(l)
				first := held
				held = nil
				return []any{
					map[string]any{"jsonrpc": "2.0", "id": first, "result": map[string]any{"stopReason": "end_turn"}},
					map[string]any{"jsonrpc": "2.0", "method": "session/update", "params": map[string]any{"sessionId": p.SessionID, "update": map[string]any{"sessionUpdate": "agent_message_chunk", "content": map[string]any{"type": "text", "text": "you added: " + p.Prompt[0].Text}}}},
					map[string]any{"jsonrpc": "2.0", "id": l.ID, "result": map[string]any{"stopReason": "end_turn"}},
				}, true
			case p.Prompt[0].Text == "/compact":
				heard(l)
				waitACPCompactGate()
				return []any{
					map[string]any{"jsonrpc": "2.0", "method": "session/update", "params": map[string]any{"sessionId": p.SessionID, "update": map[string]any{"sessionUpdate": "usage_update", "used": int64(15317), "size": int64(1048576)}}},
					map[string]any{"jsonrpc": "2.0", "id": l.ID, "result": map[string]any{"stopReason": "end_turn", "usage": map[string]any{"inputTokens": 3127, "outputTokens": 479, "cachedReadTokens": 11711, "cachedWriteTokens": 0, "thoughtTokens": 51, "totalTokens": 15317}}},
				}, true
			}
		}
		if !matchesNext && l.Method == "session/resume" {
			heard(l)
			return []any{map[string]any{"jsonrpc": "2.0", "id": l.ID, "result": resumed}}, true
		}
		if !matchesNext && switcher != nil {
			if answer, ok := switcher(l); ok {
				return []any{answer}, true
			}
		}
		return nil, false
	})
}

// sweep is each model's thought_level option as a real agent answered a switch to that model, nil for a model it
// offered none on: journals/<agent>.efforts.json, cut from the sweeps on seed s-w2xhhp. A model the sweep never
// reached is absent.
type sweep map[string]map[string]any

//go:embed journals/*.efforts.json
var sweeps embed.FS

func sweepOf(agent string) sweep {
	data, err := sweeps.ReadFile(path.Join("journals", agent+".efforts.json"))
	if err != nil {
		return nil
	}
	var s sweep
	if json.Unmarshal(data, &s) != nil {
		return nil
	}
	return s
}

// SweptEfforts are the efforts agent offered on each model its sweep reached, without a stand-in effort "default"; an
// empty list for a model it offered none on.
func SweptEfforts(agent string) map[string][]string {
	efforts := map[string][]string{}
	for model, option := range sweepOf(agent) {
		levels := []string{}
		entries, _ := option["options"].([]any)
		for _, e := range entries {
			if entry, _ := e.(map[string]any); entry["value"] != "default" {
				levels = append(levels, entry["value"].(string))
			}
		}
		efforts[model] = levels
	}
	return efforts
}

// on is the recorded config options of a session on the model and effort runs names, each where its option offers
// it, with the thought_level option the sweep's agent answered for that model.
func (s sweep) on(recorded []map[string]any, runs map[any]string) []any {
	options := make([]any, 0, len(recorded))
	hasEffort := false
	for _, o := range recorded {
		if option, swept := s[runs["model"]]; o["category"] == "thought_level" && swept {
			hasEffort = true
			if option == nil {
				continue
			}
			o = maps.Clone(option)
		}
		if value := runs[o["category"]]; offersValue(o, value) {
			o = maps.Clone(o)
			o["currentValue"] = value
		}
		options = append(options, o)
	}
	if !hasEffort {
		if option := s[runs["model"]]; option != nil {
			o := maps.Clone(option)
			if value := runs["thought_level"]; offersValue(o, value) {
				o["currentValue"] = value
			}
			options = append(options, o)
		}
	}
	return options
}

func offersValue(option map[string]any, value string) bool {
	values, _ := option["options"].([]any)
	return value != "" && slices.ContainsFunc(values, func(v any) bool { entry, _ := v.(map[string]any); return entry["value"] == value })
}

// switcher answers a switch of the model the recording never made with the options the sweep's agent answered,
// and refuses a model the sweep never reached.
func (s sweep) switcher(script []acpExchange) func(acpLine) (any, bool) {
	if s == nil {
		return nil
	}
	var recorded []map[string]any
	for _, ex := range script {
		if ex.expect.Method == "session/new" {
			recorded = newSessionOptions(ex)
		}
	}
	return func(l acpLine) (any, bool) {
		var p struct {
			ConfigID string `json:"configId"`
			Value    string `json:"value"`
		}
		if l.Method != "session/set_config_option" || json.Unmarshal(l.Params, &p) != nil {
			return nil, false
		}
		switch categoryOf(recorded, p.ConfigID) {
		case "mode":
			return map[string]any{"jsonrpc": "2.0", "id": l.ID, "result": map[string]any{"configOptions": s.on(recorded, map[any]string{"mode": p.Value})}}, true
		case "model":
		default:
			return nil, false
		}
		if _, swept := s[p.Value]; !swept {
			return map[string]any{"jsonrpc": "2.0", "id": l.ID, "error": map[string]any{"code": -32602, "message": "no value " + p.Value + " for " + p.ConfigID}}, true
		}
		return map[string]any{"jsonrpc": "2.0", "id": l.ID, "result": map[string]any{"configOptions": s.on(recorded, map[any]string{"model": p.Value})}}, true
	}
}

// resumeAnswer is what the agent answers a session/resume the recording does not have: the result of its recorded
// session/new. agy 1.5.25 and 1.5.27 answered both with the same result, on seed s-sejrwe.
func resumeAnswer(script []acpExchange) json.RawMessage {
	for _, ex := range script {
		if ex.expect.Method != "session/new" {
			continue
		}
		for _, line := range ex.reply {
			var answer acpLine
			if json.Unmarshal(line, &answer) == nil && len(answer.Result) > 0 {
				return answer.Result
			}
		}
	}
	return nil
}

// newSessionOptions are the config options a recorded session/new answered with.
func newSessionOptions(ex acpExchange) []map[string]any {
	for _, line := range ex.reply {
		var answer struct {
			Result struct {
				ConfigOptions []map[string]any `json:"configOptions"`
			} `json:"result"`
		}
		if json.Unmarshal(line, &answer) == nil && len(answer.Result.ConfigOptions) > 0 {
			return answer.Result.ConfigOptions
		}
	}
	return nil
}

func categoryOf(options []map[string]any, id string) any {
	for _, o := range options {
		if o["id"] == id {
			return o["category"]
		}
	}
	return nil
}

// sessionRead is the session call a line is, as the kit hears of it from a scripted agent.
func sessionRead(l acpLine) (ACPRead, bool) {
	switch l.Method {
	case "session/new", "session/resume", "session/load":
		var p acpSessionParams
		_ = json.Unmarshal(l.Params, &p)
		return p.read(l.Method), true
	case "session/prompt":
		var p struct {
			Prompt []struct {
				Text string `json:"text"`
			} `json:"prompt"`
		}
		_ = json.Unmarshal(l.Params, &p)
		var words []string
		for _, block := range p.Prompt {
			words = append(words, block.Text)
		}
		return ACPRead{Method: l.Method, Text: strings.Join(words, ""), Blocks: words}, true
	case "session/cancel":
		return ACPRead{Method: l.Method}, true
	}
	return ACPRead{}, false
}
