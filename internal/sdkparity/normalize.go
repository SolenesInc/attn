package sdkparity

import (
	"encoding/json"
	"fmt"
	"maps"
	"regexp"
	"slices"
	"sort"
	"strings"
)

type Channel string

const (
	ChannelArgv      Channel = "argv"
	ChannelEnv       Channel = "env"
	ChannelStdin     Channel = "stdin"
	ChannelStdout    Channel = "stdout"
	ChannelLifecycle Channel = "lifecycle"
	ChannelStderr    Channel = "stderr"
	ChannelYielded   Channel = "yielded"
	ChannelCallbacks Channel = "callbacks"
	ChannelCalls     Channel = "calls"
	ChannelErrors    Channel = "errors"
	ChannelAPI       Channel = "api"
)

var AllChannels = []Channel{ChannelArgv, ChannelEnv, ChannelStdin, ChannelStdout, ChannelLifecycle, ChannelStderr, ChannelYielded, ChannelCallbacks, ChannelCalls, ChannelErrors, ChannelAPI}

type Item struct {
	Thread string
	Value  json.RawMessage
}

type Channels map[Channel][]Item

var idPatterns = []struct {
	kind    string
	pattern *regexp.Regexp
}{
	{"uuid", regexp.MustCompile(`[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}`)},
	{"msg", regexp.MustCompile(`\bmsg_[A-Za-z0-9]+`)},
	{"toolu", regexp.MustCompile(`\btoolu_[A-Za-z0-9_]+`)},
}

var idKeys = map[string]string{
	"request_id": "req", "requestId": "req", "task_id": "task", "parent_task_id": "task", "waiting_task_ids": "task", "backgroundTaskId": "task", "agent_id": "agent", "agentId": "agent", "agentID": "agent", "x-claude-code-agent-id": "agent", "run_id": "run", "runId": "run",
}

var (
	volatileKeys     = []string{"written_at", "timestamp", "total_cost_usd", "costUSD", "fast_mode_state", "pid", "start_time", "end_time", "durationSeconds"}
	messagingSocket  = regexp.MustCompile(`[^"\s]*/cc-socks/\d+\.sock`)
	isoTime          = regexp.MustCompile(`^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$`)
	volatileChannels = []Channel{ChannelStdout, ChannelYielded, ChannelCallbacks, ChannelCalls, ChannelErrors}
	cliTextChannels  = append(slices.Clone(volatileChannels), ChannelStderr, ChannelAPI)
	hexDigest        = regexp.MustCompile(`\b[0-9a-f]{64}\b`)
	durationTag      = regexp.MustCompile(`(<\w+_ms>)\d+(</\w+_ms>)`)
	durationLine     = regexp.MustCompile(`(\b\w+_ms: )\d+`)
	cliDate          = regexp.MustCompile(`(Today's date is )\d{4}-\d{2}-\d{2}`)
	platformEnv      = []string{"__CF_USER_TEXT_ENCODING"}
	volatileHeaders  = []string{"x-claude-code-session-id", "x-stainless-retry-count", "x-stainless-runtime-version", "content-length"}
)

const SDKPlaceholder = "<sdk>"

func Normalize(r Recording) Channels {
	ch := Channels{}
	for _, s := range r.Spawns {
		ch[ChannelArgv] = append(ch[ChannelArgv], Item{Value: mustJSON(s.Argv)})
		var env []string
		for _, e := range s.Env {
			key := strings.TrimLeft(strings.SplitN(e, "=", 2)[0], "+~-")
			if slices.Contains(platformEnv, key) {
				continue
			}
			if r.Meta.SDK != "" {
				if k, v, ok := strings.Cut(e, "="); ok && v == r.Meta.SDK {
					e = k + "=" + SDKPlaceholder
				}
			}
			env = append(env, e)
		}
		sort.Strings(env)
		ch[ChannelEnv] = append(ch[ChannelEnv], Item{Value: mustJSON(env)})
	}
	for _, e := range r.Wire {
		switch e.Dir {
		case DirIn:
			ch[ChannelStdin] = append(ch[ChannelStdin], Item{Value: wireValue(e)})
		case DirOut:
			ch[ChannelStdout] = append(ch[ChannelStdout], Item{Thread: threadOf(e.Line), Value: wireValue(e)})
		case DirStderr:
			ch[ChannelStderr] = append(ch[ChannelStderr], Item{Value: wireValue(e)})
		default:
			ch[ChannelLifecycle] = append(ch[ChannelLifecycle], Item{Value: mustJSON(lifecycleText(e))})
		}
	}
	for _, line := range r.Yielded {
		ch[ChannelYielded] = append(ch[ChannelYielded], Item{Thread: threadOf(line), Value: line})
	}
	for _, c := range []struct {
		ch    Channel
		lines []json.RawMessage
	}{{ChannelCallbacks, r.Callbacks}, {ChannelCalls, r.Calls}, {ChannelErrors, r.Errors}, {ChannelAPI, r.API}} {
		for _, line := range c.lines {
			ch[c.ch] = append(ch[c.ch], Item{Value: line})
		}
	}
	for _, c := range AllChannels {
		ch[c] = normalizeChannel(c, ch[c])
	}
	return ch
}

func wireValue(e WireEvent) json.RawMessage {
	v := map[string]any{}
	if e.Line != nil {
		v["line"] = json.RawMessage(e.Line)
	} else if e.Raw != nil {
		v["raw"] = *e.Raw
	}
	if e.Unterminated {
		v["unterminated"] = true
	}
	if e.Proc != 0 {
		v["proc"] = e.Proc
	}
	return mustJSON(v)
}

func lifecycleText(e WireEvent) string {
	text := e.Dir
	switch {
	case e.Signal != "":
		text += " " + e.Signal
	case e.Code != nil:
		text += fmt.Sprintf(" %d", *e.Code)
	}
	if e.Proc != 0 {
		text = fmt.Sprintf("proc %d: %s", e.Proc, text)
	}
	return text
}

func lifecycleEvent(item Item) (proc int, event string) {
	var text string
	_ = json.Unmarshal(item.Value, &text)
	if _, err := fmt.Sscanf(text, "proc %d: ", &proc); err == nil {
		_, event, _ = strings.Cut(text, ": ")
		return proc, event
	}
	return 0, text
}

const (
	ThreadMain    = "main"
	ThreadControl = "control"
)

func threadOf(line json.RawMessage) string {
	var frame struct {
		Type            string  `json:"type"`
		TaskID          string  `json:"task_id"`
		ParentToolUseID *string `json:"parent_tool_use_id"`
	}
	if json.Unmarshal(line, &frame) != nil {
		return ThreadMain
	}
	switch {
	case strings.HasPrefix(frame.Type, "control_") || frame.Type == "keep_alive":
		return ThreadControl
	case frame.TaskID != "":
		return "task:" + frame.TaskID
	case frame.ParentToolUseID != nil && *frame.ParentToolUseID != "":
		return "tool:" + *frame.ParentToolUseID
	}
	return ThreadMain
}

type ordinals map[string]map[string]int

func (o ordinals) of(kind, raw string) string {
	if o[kind] == nil {
		o[kind] = map[string]int{}
	}
	n, ok := o[kind][raw]
	if !ok {
		n = len(o[kind]) + 1
		o[kind][raw] = n
	}
	return fmt.Sprintf("<%s:%d>", kind, n)
}

func (o ordinals) kindOf(raw string) (string, bool) {
	for _, kind := range slices.Sorted(maps.Values(idKeys)) {
		if _, ok := o[kind][raw]; ok {
			return kind, true
		}
	}
	return "", false
}

func (o ordinals) text(s string) string {
	for _, p := range idPatterns {
		s = p.pattern.ReplaceAllStringFunc(s, func(id string) string { return o.of(p.kind, id) })
	}
	return s
}

func normalizeChannel(c Channel, items []Item) []Item {
	ids := ordinals{}
	r := rules{volatile: slices.Contains(volatileChannels, c), cliText: slices.Contains(cliTextChannels, c)}
	out := make([]Item, len(items))
	process := func(thread, name string) {
		for i, item := range items {
			if item.Thread != thread {
				continue
			}
			v, err := decodeJSON(item.Value)
			if err != nil {
				out[i] = Item{Thread: name, Value: item.Value}
				continue
			}
			v = normalizeValue(v, "", ids, r)
			if c == ChannelAPI {
				v = dropHeaders(v)
			}
			if c == ChannelCallbacks {
				v = dropPlatformEnv(v)
			}
			out[i] = Item{Thread: name, Value: canonical(v)}
		}
	}
	for _, thread := range []string{"", ThreadMain, ThreadControl} {
		process(thread, thread)
	}
	var others []string
	for _, item := range items {
		if item.Thread != "" && item.Thread != ThreadMain && item.Thread != ThreadControl && !slices.Contains(others, item.Thread) {
			others = append(others, item.Thread)
		}
	}
	for len(others) > 0 {
		next, nextName := 0, ""
		for i, t := range others {
			if name, known := ids.known(t); known && (nextName == "" || name < nextName) {
				next, nextName = i, name
			}
		}
		thread := others[next]
		others = slices.Delete(others, next, next+1)
		process(thread, ids.thread(thread))
	}
	return out
}

func (o ordinals) known(thread string) (string, bool) {
	kind, key, _ := strings.Cut(thread, ":")
	idKind := idKeys[kind+"_id"]
	if idKind == "" {
		for _, p := range idPatterns {
			if p.pattern.MatchString(key) {
				idKind = p.kind
				key = p.pattern.FindString(key)
			}
		}
	}
	n, ok := o[idKind][key]
	return fmt.Sprintf("%s:<%s:%08d>", kind, idKind, n), ok
}

func (o ordinals) thread(thread string) string {
	kind, key, _ := strings.Cut(thread, ":")
	if idKind, ok := idKeys[kind+"_id"]; ok {
		return kind + ":" + o.of(idKind, key)
	}
	return kind + ":" + o.text(key)
}

type rules struct {
	volatile bool
	cliText  bool
}

func maskCLIText(s string) string {
	s = durationTag.ReplaceAllString(s, "${1}<volatile>${2}")
	s = durationLine.ReplaceAllString(s, "${1}<volatile>")
	s = cliDate.ReplaceAllString(s, "${1}<date>")
	return hexDigest.ReplaceAllString(s, "<hex64>")
}

func normalizeValue(v any, key string, ids ordinals, r rules) any {
	switch v := v.(type) {
	case string:
		if kind, ok := idKeys[key]; ok && v != "" {
			return ids.of(kind, v)
		}
		if kind, ok := ids.kindOf(v); ok {
			return ids.of(kind, v)
		}
		if r.volatile && isoTime.MatchString(v) {
			return "<time>"
		}
		if r.volatile {
			v = messagingSocket.ReplaceAllString(v, "<sock>")
		}
		if r.cliText {
			v = maskCLIText(v)
		}
		return ids.text(v)
	case json.Number:
		if r.volatile && (strings.HasSuffix(key, "_ms") || strings.HasSuffix(key, "Ms")) {
			return "<volatile>"
		}
		return v
	case []any:
		out := make([]any, len(v))
		for i, e := range v {
			out[i] = normalizeValue(e, key, ids, r)
		}
		return out
	case map[string]any:
		keys := make([]string, 0, len(v))
		for k := range v {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		out := make(map[string]any, len(v))
		for _, k := range keys {
			if r.volatile && (slices.Contains(volatileKeys, k) || key == "parts" && k == "length") {
				out[k] = "<volatile>"
				continue
			}
			out[ids.text(k)] = normalizeValue(v[k], k, ids, r)
		}
		return out
	}
	return v
}

func dropHeaders(v any) any {
	m, ok := v.(map[string]any)
	if !ok {
		return v
	}
	if headers, ok := m["headers"].(map[string]any); ok {
		for _, h := range volatileHeaders {
			delete(headers, h)
		}
	}
	return m
}

func dropPlatformEnv(v any) any {
	m, ok := v.(map[string]any)
	if !ok || m["callback"] != "spawnClaudeCodeProcess" {
		return v
	}
	input, ok := m["input"].(map[string]any)
	if !ok {
		return v
	}
	env, ok := input["env"].([]any)
	if !ok {
		return v
	}
	kept := make([]any, 0, len(env))
	for _, item := range env {
		if name, ok := item.(string); ok && slices.Contains(platformEnv, name) {
			continue
		}
		kept = append(kept, item)
	}
	input["env"] = kept
	return m
}

func canonical(v any) json.RawMessage {
	return encodeJSON(v)
}
