package sdkparity

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"slices"
	"sort"
	"strings"
)

type Manifest struct {
	SDK               string        `json:"sdk"`
	ClaudeCodeVersion string        `json:"claudeCodeVersion"`
	Rows              []ManifestRow `json:"rows"`
}

type ManifestRow struct {
	ID   string `json:"id"`
	Kind string `json:"kind"`
	Hash string `json:"hash"`
	Doc  string `json:"doc,omitempty"`
}

func RowHash(text string) string {
	sum := sha256.Sum256([]byte(text))
	return hex.EncodeToString(sum[:])[:16]
}

func ReadManifest(data []byte) (Manifest, error) {
	var m Manifest
	if err := json.Unmarshal(data, &m); err != nil {
		return m, err
	}
	m.Sort()
	return m, nil
}

func (m *Manifest) Sort() {
	sort.Slice(m.Rows, func(i, j int) bool { return m.Rows[i].ID < m.Rows[j].ID })
}

func (m Manifest) Encode() []byte {
	var b bytes.Buffer
	head, _ := json.Marshal(m.SDK)
	cli, _ := json.Marshal(m.ClaudeCodeVersion)
	b.WriteString("{\n  \"sdk\": " + string(head) + ",\n  \"claudeCodeVersion\": " + string(cli) + ",\n  \"rows\": [\n")
	for i, row := range m.Rows {
		var line bytes.Buffer
		enc := json.NewEncoder(&line)
		enc.SetEscapeHTML(false)
		_ = enc.Encode(row)
		b.WriteString("    " + strings.TrimSuffix(line.String(), "\n"))
		if i < len(m.Rows)-1 {
			b.WriteString(",")
		}
		b.WriteString("\n")
	}
	b.WriteString("  ]\n}\n")
	return b.Bytes()
}

func (m Manifest) Declares(id string) bool {
	i := sort.Search(len(m.Rows), func(i int) bool { return m.Rows[i].ID >= id })
	return i < len(m.Rows) && m.Rows[i].ID == id
}

func (m Manifest) members(owner string) []string {
	var names []string
	prefix := "member:" + owner + "."
	for _, row := range m.Rows {
		if name, ok := strings.CutPrefix(row.ID, prefix); ok && !strings.Contains(name, ".") {
			names = append(names, name)
		}
	}
	return names
}

func (m Manifest) declaresUnder(prefix string) bool {
	i := sort.Search(len(m.Rows), func(i int) bool { return m.Rows[i].ID >= prefix })
	return i < len(m.Rows) && strings.HasPrefix(m.Rows[i].ID, prefix)
}

type Observed struct {
	Argv, Env, Sent, Asked, Stdout, Yielded, HookEvents []string
}

func Observe(r Recording) Observed {
	var o Observed
	for _, s := range r.Spawns {
		o.Argv = append(o.Argv, argvForms(s.Argv)...)
		for _, op := range s.Env {
			key, _, _ := strings.Cut(op[1:], "=")
			if slices.Contains(platformEnv, key) {
				continue
			}
			o.Env = append(o.Env, key)
		}
	}
	for _, e := range r.Wire {
		if e.Line == nil || (e.Dir != DirIn && e.Dir != DirOut) {
			continue
		}
		var line struct {
			Type    string
			Subtype any
			Request struct {
				Subtype string
				Input   struct {
					HookEventName string `json:"hook_event_name"`
				}
			}
		}
		if json.Unmarshal(e.Line, &line) != nil || line.Type == "" {
			continue
		}
		if e.Dir == DirIn {
			if line.Type == "control_request" {
				o.Sent = append(o.Sent, line.Request.Subtype)
			}
			continue
		}
		o.Stdout = append(o.Stdout, lineKind(e.Line))
		if line.Type == "control_request" {
			o.Asked = append(o.Asked, line.Request.Subtype)
			if line.Request.Subtype == "hook_callback" && line.Request.Input.HookEventName != "" {
				o.HookEvents = append(o.HookEvents, line.Request.Input.HookEventName)
			}
		}
	}
	for _, y := range r.Yielded {
		o.Yielded = append(o.Yielded, lineKind(y))
	}
	for _, set := range []*[]string{&o.Argv, &o.Env, &o.Sent, &o.Asked, &o.Stdout, &o.Yielded, &o.HookEvents} {
		slices.Sort(*set)
		*set = slices.Compact(*set)
	}
	return o
}

func lineKind(line json.RawMessage) string {
	var frame struct {
		Type    string
		Subtype any
	}
	if json.Unmarshal(line, &frame) != nil {
		return ""
	}
	if subtype, ok := frame.Subtype.(string); ok && subtype != "" {
		return frame.Type + "/" + subtype
	}
	return frame.Type
}

func argvForms(argv []string) []string {
	var forms []string
	for i := 0; i < len(argv); i++ {
		arg := argv[i]
		switch {
		case !strings.HasPrefix(arg, "-"):
			forms = append(forms, "#positional")
		case strings.Contains(arg, "="):
			flag, _, _ := strings.Cut(arg, "=")
			forms = append(forms, flag+"=")
		case i+1 < len(argv) && !strings.HasPrefix(argv[i+1], "-"):
			forms = append(forms, arg+"+")
			i++
		default:
			forms = append(forms, arg)
		}
	}
	return forms
}

func (m Manifest) stdoutRow(kind string) string {
	if m.Declares("wire.stdout:" + kind) {
		return "wire.stdout:" + kind
	}
	if typ, _, ok := strings.Cut(kind, "/"); ok && m.Declares("wire.stdout:"+typ) && !m.declaresUnder("wire.stdout:"+typ+"/") {
		return "wire.stdout:" + typ
	}
	return "capture.stdout:" + kind
}

func (m Manifest) requestRow(subtype, undeclared string) string {
	if m.Declares("wire.control_request:" + subtype) {
		return "wire.control_request:" + subtype
	}
	return undeclared + subtype
}

func (m Manifest) RowsOf(o Observed) []string {
	var rows []string
	for _, a := range o.Argv {
		rows = append(rows, "capture.argv:"+a)
	}
	for _, e := range o.Env {
		rows = append(rows, "capture.env:"+e)
	}
	for _, s := range o.Sent {
		rows = append(rows, m.requestRow(s, "capture.control_request:"))
	}
	for _, s := range o.Asked {
		rows = append(rows, m.requestRow(s, "capture.control_inbound:"))
	}
	for _, k := range o.Stdout {
		rows = append(rows, m.stdoutRow(k))
		if !slices.Contains(o.Yielded, k) && m.Declares("capture.filtered:"+k) {
			rows = append(rows, "capture.filtered:"+k)
		}
	}
	for _, h := range o.HookEvents {
		rows = append(rows, "enum:HookEvent="+h)
	}
	slices.Sort(rows)
	return slices.Compact(rows)
}

func (m Manifest) CaptureRows(recordings []Recording) []ManifestRow {
	var stdout, yielded, rows []string
	for _, r := range recordings {
		o := Observe(r)
		stdout = append(stdout, o.Stdout...)
		yielded = append(yielded, o.Yielded...)
		rows = append(rows, m.RowsOf(o)...)
	}
	for _, k := range stdout {
		if !slices.Contains(yielded, k) {
			rows = append(rows, "capture.filtered:"+k)
		}
	}
	slices.Sort(rows)
	var out []ManifestRow
	for _, id := range slices.Compact(rows) {
		if strings.HasPrefix(id, "capture.") {
			out = append(out, ManifestRow{ID: id, Kind: "capture", Hash: RowHash(id)})
		}
	}
	return out
}

func (m Manifest) Exercised(sc Scenario, r Recording) []string {
	rows := m.RowsOf(Observe(r))
	for _, entry := range sc.Changelog {
		rows = append(rows, "changelog:"+entry)
	}
	for _, q := range sc.Queries {
		rows = append(rows, "member:Options.pathToClaudeCodeExecutable")
		var options map[string]json.RawMessage
		_ = json.Unmarshal(q.Options, &options)
		for key := range options {
			rows = append(rows, "member:Options."+key)
		}
		if q.Aborted {
			rows = append(rows, "member:Options.abortController")
		}
		for _, s := range q.Steps {
			switch {
			case s.Call != "":
				rows = append(rows, "member:Query."+s.Call)
			case s.End == EndClose:
				rows = append(rows, "member:Query.close")
			case s.End == EndAbort:
				rows = append(rows, "member:Options.abortController")
			}
		}
		if q.Entry == EntryPrewarm {
			var claim map[string]json.RawMessage
			_ = json.Unmarshal(q.Claim, &claim)
			rows = append(rows, "export:prewarm", "member:ClaimOptions.cwd", "member:SpareProcess.claimed")
			for key := range claim {
				rows = append(rows, "member:ClaimOptions."+key)
			}
			claimsAtAStep := false
			for _, s := range q.Steps {
				switch {
				case s.Spare != "":
					claimsAtAStep = true
					rows = append(rows, "member:SpareProcess."+string(s.Spare))
				case s.Await == "spare:exited":
					rows = append(rows, "member:SpareProcess.exited")
				}
			}
			if !claimsAtAStep {
				rows = append(rows, "member:SpareProcess.claim")
			}
		}
	}
	for _, server := range sc.MCP {
		if server.CreateSdkMcpServer {
			rows = append(rows, "export:createSdkMcpServer", "export:tool", "member:CreateSdkMcpServerOptions.name", "member:CreateSdkMcpServerOptions.tools",
				"member:SdkMcpToolDefinition.name", "member:SdkMcpToolDefinition.description", "member:SdkMcpToolDefinition.inputSchema", "member:SdkMcpToolDefinition.handler")
		}
	}
	if len(sc.Callbacks.CanUseTool) > 0 {
		rows = append(rows, "member:Options.canUseTool")
	}
	if len(sc.Callbacks.Hooks) > 0 {
		rows = append(rows, "member:Options.hooks")
	}
	if len(sc.Callbacks.OnElicitation) > 0 {
		rows = append(rows, "member:Options.onElicitation")
	}
	if len(sc.Callbacks.OnUserDialog) > 0 {
		rows = append(rows, "member:Options.onUserDialog")
	}
	if sc.Callbacks.Stderr {
		rows = append(rows, "member:Options.stderr")
	}
	for event := range sc.Callbacks.Hooks {
		rows = append(rows, "enum:HookEvent="+event)
	}
	slices.Sort(rows)
	return slices.Compact(rows)
}

func Exercisable(id string) bool {
	for _, prefix := range []string{"wire.", "capture.", "enum:HookEvent="} {
		if strings.HasPrefix(id, prefix) {
			return true
		}
	}
	for _, owner := range []string{"member:Options.", "member:Query."} {
		if name, ok := strings.CutPrefix(id, owner); ok && !strings.Contains(name, ".") {
			return true
		}
	}
	return false
}
