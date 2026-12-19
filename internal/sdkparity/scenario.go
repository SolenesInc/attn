package sdkparity

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"path"
	"regexp"
	"slices"
	"sort"
	"strconv"
	"strings"
	"time"
)

type Tag string

const (
	TagLive   Tag = "live"
	TagTiming Tag = "timing"
	TagSlow   Tag = "slow"
)

type Entry string

const (
	EntryQuery   Entry = "query"
	EntryStartup Entry = "startup"
	EntryPrewarm Entry = "prewarm"
)

type PromptKind string

const (
	PromptString PromptKind = "string"
	PromptStream PromptKind = "stream"
)

type EndKind string

const (
	EndInput  EndKind = "input"
	EndClose  EndKind = "close"
	EndAbort  EndKind = "abort"
	EndReturn EndKind = "return"
	EndThrow  EndKind = "throw"
)

var Families = []string{
	"spawn", "settings", "sessions", "turns", "frames", "kinds", "context", "permissions", "hooks",
	"control", "interrupt", "mcp", "background", "errors", "lifecycle", "attn-chat", "headless",
}

type Scenario struct {
	Name      string
	Tags      []Tag
	Changelog []string
	Files     map[string]string
	Queries   []QuerySpec
	Callbacks Callbacks
	Model     json.RawMessage
	MCP       map[string]MCPServer
	CLI       *CLIScript
	ParentEnv map[string]string
}

type MCPTransport string

const (
	MCPStdio MCPTransport = "stdio"
	MCPHTTP  MCPTransport = "http"
	MCPSSE   MCPTransport = "sse"
	MCPSDK   MCPTransport = "sdk"
)

// An MCPServer is a fake MCP server a scenario declares; a query's options name it as "$mcp:<name>". An sdk server
// with CreateSdkMcpServer is the SDK's own, built by createSdkMcpServer and tool() with each tool's inputSchema in zod.
// On an sdk server the driver builds, Wait holds the answer to each message of a method until a resolve step names
// the method's label.
type MCPServer struct {
	Transport          MCPTransport      `json:"transport"`
	CreateSdkMcpServer bool              `json:"createSdkMcpServer,omitempty"`
	Headers            map[string]string `json:"headers,omitempty"`
	Tools              []MCPTool         `json:"tools,omitempty"`
	Resources          []MCPResource     `json:"resources,omitempty"`
	Wait               map[string]string `json:"wait,omitempty"`
}

// An MCPTool answers every call with Result, or on a createSdkMcpServer server its handler throws an Error with the
// message Throw. With Elicit, a stdio server first sends elicitation/create with those params and waits for the
// answer; a url-mode elicit it answers with accept is then confirmed by notifications/elicitation/complete.
type MCPTool struct {
	Name        string          `json:"name"`
	Description string          `json:"description,omitempty"`
	InputSchema json.RawMessage `json:"inputSchema"`
	Result      json.RawMessage `json:"result,omitempty"`
	Throw       string          `json:"throw,omitempty"`
	Elicit      json.RawMessage `json:"elicit,omitempty"`
}

type MCPResource struct {
	URI      string `json:"uri"`
	Name     string `json:"name"`
	MimeType string `json:"mimeType,omitempty"`
	Text     string `json:"text"`
}

// ExpectStdinEnd is the expect of a CLI step that waits for stdin to end.
const ExpectStdinEnd = "stdin_end"

// CLIScript is what the scripted CLI does in place of claude, one step after another. After the last step it reads
// stdin to its end and exits 0, or with ignore_eof keeps running until a signal ends it.
type CLIScript struct {
	Steps []CLIStep
}

// CLIStep is one step of a CLI script; exactly one of its actions is set. Declared cites the sdk.d.ts declaration
// row of a frame no real-CLI recording shows. Unterminated writes an emit's line with no newline, as the last thing
// the CLI writes. An Expect of ExpectStdinEnd waits for stdin to end; Sleep waits that long, on the bubble's clock in
// process.
type CLIStep struct {
	Expect        string
	Sleep         time.Duration
	Answer        json.RawMessage
	Emit          json.RawMessage
	EmitRaw       *string
	Ask           json.RawMessage
	Cancel        bool
	IgnoreEOF     bool
	IgnoreSigterm bool
	Stderr        *string
	Exit          *int
	Declared      string
	Unterminated  bool
}

// Frame is the frame a step writes to stdout, nil for a step that writes none or only raw text.
func (s CLIStep) Frame() json.RawMessage {
	switch {
	case s.Answer != nil:
		return s.Answer
	case s.Emit != nil:
		return s.Emit
	case s.Ask != nil:
		return s.Ask
	}
	return nil
}

func (s Scenario) Has(tag Tag) bool {
	return slices.Contains(s.Tags, tag)
}

func (s Scenario) Family() string {
	family, _, _ := strings.Cut(s.Name, "/")
	return family
}

type QuerySpec struct {
	Entry          Entry
	Aborted        bool
	Prompt         PromptKind
	StartupTimeout *time.Duration
	Options        json.RawMessage
	Claim          json.RawMessage
	Steps          []StepSpec
}

type StepSpec struct {
	Send    *Send
	Await   string
	Call    string
	Args    []json.RawMessage
	As      string
	Resolve string
	Release string
	Pause   bool
	Resume  bool
	End     EndKind
	Spare   SpareAction
	Kill    string
}

// SpareAction is what a spare step does to a prewarm entry's spare: claim it with the query's prompt and claim
// options, or close it.
type SpareAction string

const (
	SpareClaim SpareAction = "claim"
	SpareClose SpareAction = "close"
)

// Send is what a send step writes to the prompt stream: Text or Message builds a user message, and Item is a value the
// stream yields as it is, whatever its type.
type Send struct {
	Text    string
	Message json.RawMessage
	Item    json.RawMessage
}

type Callbacks struct {
	CanUseTool    []ToolAnswer
	Hooks         map[string][]HookAnswer
	OnElicitation []CallAnswer
	OnUserDialog  []CallAnswer
	Stderr        bool
}

// CallAnswer answers one call of a callback, in order.
type CallAnswer struct {
	Answer json.RawMessage
	Wait   string
}

type ToolAnswer struct {
	Tool   string
	Answer json.RawMessage
	Wait   string
}

type HookAnswer struct {
	Matcher   string
	Timeout   *int
	OnFailure string
	Answer    json.RawMessage
	Wait      string
}

type ScenarioError struct {
	File string
	Path string
	Msg  string
}

func (e *ScenarioError) Error() string {
	if e.Path == "" {
		return e.File + ": " + e.Msg
	}
	return e.File + ": " + e.Path + ": " + e.Msg
}

var (
	sendKeys       = []string{"text", "content", "item", "priority", "uuid", "shouldQuery", "isSynthetic", "client_composed", "origin", "timestamp"}
	callerOwned    = []string{"pathToClaudeCodeExecutable", "canUseTool", "hooks", "onElicitation", "onUserDialog", "abortController", "stderr"}
	spawnOnly      = []string{"env", "cwd", "executable", "executableArgs", "spawnClaudeCodeProcess"}
	messageAwait   = regexp.MustCompile(`^message:[a-z_]+(/[a-z_]+)?$`)
	sessionRef     = regexp.MustCompile(`^\$session:(\d+)$`)
	mcpRef         = regexp.MustCompile(`^\$mcp:(.*)$`)
	labelPattern   = regexp.MustCompile(`^[A-Za-z0-9_.-]+$`)
	mcpName        = regexp.MustCompile(`^[A-Za-z0-9_-]+$`)
	stepActionKeys = []string{"send", "await", "call", "resolve", "release", "pause", "resume", "end", "spare", "kill"}
	cliActionKeys  = []string{"expect", "sleep", "answer", "emit", "emit_raw", "ask", "cancel", "ignore_eof", "ignore_sigterm", "stderr", "exit"}
	frameKind      = regexp.MustCompile(`^[a-z_]+(/[a-z_]+)?$`)
)

func ParseScenario(file string, data []byte, m Manifest) (Scenario, error) {
	p := &parser{file: file, manifest: m}
	sc := p.scenario(data)
	if p.err != nil {
		return Scenario{}, p.err
	}
	return sc, nil
}

type parser struct {
	file     string
	manifest Manifest
	mcp      map[string]MCPServer
	mcpUsed  map[string]bool
	err      error
}

func (p *parser) fail(at, format string, args ...any) {
	if p.err == nil {
		p.err = &ScenarioError{File: p.file, Path: at, Msg: fmt.Sprintf(format, args...)}
	}
}

func (p *parser) object(at string, data json.RawMessage, allowed ...string) map[string]json.RawMessage {
	var fields map[string]json.RawMessage
	if err := strictUnmarshal(data, &fields); err != nil || fields == nil {
		p.fail(at, "want a JSON object")
		return nil
	}
	for key := range fields {
		if !slices.Contains(allowed, key) {
			p.fail(at+"."+key, "unknown key; the keys here are %s", strings.Join(allowed, ", "))
		}
	}
	return fields
}

func (p *parser) decode(at string, data json.RawMessage, into any) bool {
	if err := strictUnmarshal(data, into); err != nil {
		p.fail(at, "%v", err)
		return false
	}
	return true
}

func strictUnmarshal(data []byte, into any) error {
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.DisallowUnknownFields()
	dec.UseNumber()
	if err := dec.Decode(into); err != nil {
		return err
	}
	if _, err := dec.Token(); !errors.Is(err, io.EOF) {
		return errors.New("trailing data after the JSON value")
	}
	return nil
}

func (p *parser) scenario(data []byte) Scenario {
	var sc Scenario
	family, name, ok := scenarioName(p.file)
	if !ok {
		p.fail("", "a scenario lives at scenarios/<family>/<name>.json")
		return sc
	}
	if !slices.Contains(Families, family) {
		p.fail("", "%s is not a family; the families are %s", family, strings.Join(Families, ", "))
	}
	sc.Name = family + "/" + name
	top := p.object("$", data, "tags", "changelog", "files", "queries", "callbacks", "model", "mcp", "cli", "parentEnv")
	if top == nil {
		return sc
	}
	if raw, ok := top["tags"]; ok {
		var tags []Tag
		if p.decode("$.tags", raw, &tags) {
			for i, t := range tags {
				if t != TagLive && t != TagTiming && t != TagSlow {
					p.fail(fmt.Sprintf("$.tags[%d]", i), "%q is not a tag; tags are live, timing and slow", t)
				}
			}
			sc.Tags = tags
		}
	}
	if raw, ok := top["changelog"]; ok && p.decode("$.changelog", raw, &sc.Changelog) {
		for i, entry := range sc.Changelog {
			if len(p.manifest.Rows) > 0 && !p.manifest.Declares("changelog:"+entry) {
				p.fail(fmt.Sprintf("$.changelog[%d]", i), "%s is not a changelog entry of SDK %s", entry, p.manifest.SDK)
			}
		}
	}
	if raw, ok := top["files"]; ok && p.decode("$.files", raw, &sc.Files) {
		for name := range sc.Files {
			if !strings.HasPrefix(name, "work/") || !isLocalPath(name) {
				p.fail("$.files."+name, "a file path is relative to the run root and starts with work/")
			}
		}
	}
	if raw, ok := top["model"]; ok {
		sc.Model = raw
	}
	if raw, ok := top["parentEnv"]; ok {
		p.decode("$.parentEnv", raw, &sc.ParentEnv)
	}
	sc.MCP = p.mcpServers(top["mcp"])
	if raw, ok := top["cli"]; ok {
		if sc.Model != nil {
			p.fail("$.cli", "the scripted CLI sends the model nothing; a scenario has a model or a cli, not both")
		}
		sc.CLI = p.cli(raw)
	}
	sc.Callbacks = p.callbacks(top["callbacks"])
	raw, ok := top["queries"]
	var queries []json.RawMessage
	if !ok || !p.decode("$.queries", raw, &queries) || len(queries) == 0 {
		p.fail("$.queries", "a scenario runs at least one query")
		return sc
	}
	waits := sc.Callbacks.waits()
	for _, s := range sc.MCP {
		for _, label := range s.Wait {
			waits[label] = true
		}
	}
	resolved := map[string]bool{}
	for i, q := range queries {
		sc.Queries = append(sc.Queries, p.query(fmt.Sprintf("$.queries[%d]", i), q, i, sc.Callbacks, waits, resolved))
	}
	for label := range waits {
		if !resolved[label] {
			p.fail("$", "the wait %q is never resolved by a step", label)
		}
	}
	for _, name := range slices.Sorted(maps.Keys(sc.MCP)) {
		if !p.mcpUsed[name] {
			p.fail("$.mcp."+name, "no query uses this server; give it to one in options.mcpServers as \"$mcp:%s\"", name)
		}
	}
	return sc
}

func zodShaped(schema json.RawMessage) bool {
	var object struct {
		Type       string                     `json:"type"`
		Properties map[string]json.RawMessage `json:"properties"`
		Required   []string                   `json:"required"`
	}
	decoder := json.NewDecoder(bytes.NewReader(schema))
	decoder.DisallowUnknownFields()
	if decoder.Decode(&object) != nil || object.Type != "object" {
		return false
	}
	for _, property := range object.Properties {
		var p struct {
			Type string `json:"type"`
		}
		decoder := json.NewDecoder(bytes.NewReader(property))
		decoder.DisallowUnknownFields()
		if decoder.Decode(&p) != nil || !slices.Contains([]string{"string", "number", "boolean"}, p.Type) {
			return false
		}
	}
	for _, name := range object.Required {
		if _, ok := object.Properties[name]; !ok {
			return false
		}
	}
	return true
}

func (p *parser) mcpServers(raw json.RawMessage) map[string]MCPServer {
	p.mcpUsed = map[string]bool{}
	if raw == nil {
		return nil
	}
	var servers map[string]MCPServer
	if !p.decode("$.mcp", raw, &servers) {
		return nil
	}
	for name, s := range servers {
		at := "$.mcp." + name
		if !mcpName.MatchString(name) {
			p.fail(at, "a server name is letters, digits, '_' or '-', as it becomes part of each tool's name")
		}
		if !slices.Contains([]MCPTransport{MCPStdio, MCPHTTP, MCPSSE, MCPSDK}, s.Transport) {
			p.fail(at+".transport", "transport is stdio, http, sse or sdk")
		}
		if s.Transport == MCPSDK && len(s.Resources) > 0 {
			p.fail(at+".resources", "an sdk server built with createSdkMcpServer offers tools only")
		}
		if s.CreateSdkMcpServer && s.Transport != MCPSDK {
			p.fail(at+".createSdkMcpServer", "only an sdk server is built with createSdkMcpServer")
		}
		if len(s.Headers) > 0 && s.Transport != MCPHTTP {
			p.fail(at+".headers", "only an http server has headers")
		}
		if len(s.Wait) > 0 && (s.Transport != MCPSDK || s.CreateSdkMcpServer) {
			p.fail(at+".wait", "only an sdk server the driver builds, not one built with createSdkMcpServer, holds its answers")
		}
		for method, label := range s.Wait {
			if method == "" || !labelPattern.MatchString(label) {
				p.fail(at+".wait", "wait maps a JSON-RPC method to a label of letters, digits, '_', '.' or '-'")
			}
		}
		if len(s.Tools) == 0 && len(s.Resources) == 0 {
			p.fail(at, "a server offers at least one tool or resource")
		}
		tools := map[string]bool{}
		for i, t := range s.Tools {
			tat := fmt.Sprintf("%s.tools[%d]", at, i)
			if t.Name == "" || tools[t.Name] {
				p.fail(tat+".name", "each tool has its own name")
			}
			tools[t.Name] = true
			if !isJSONObject(t.InputSchema) {
				p.fail(tat+".inputSchema", "inputSchema is a JSON Schema object")
			} else if s.CreateSdkMcpServer && !zodShaped(t.InputSchema) {
				p.fail(tat+".inputSchema", "a createSdkMcpServer tool's inputSchema is {\"type\": \"object\", \"properties\", \"required\"} with each property {\"type\": \"string\"}, number or boolean, the shapes the driver builds in zod")
			}
			switch {
			case t.Throw != "" && !s.CreateSdkMcpServer:
				p.fail(tat+".throw", "only a createSdkMcpServer tool has a handler that throws")
			case t.Throw != "" && t.Result != nil:
				p.fail(tat, "a tool either throws or returns its result")
			case t.Throw == "" && !isJSONObject(t.Result):
				p.fail(tat+".result", "result is the CallToolResult the call returns, such as {\"content\": [{\"type\": \"text\", \"text\": \"…\"}]}")
			}
			if t.Elicit != nil {
				if s.Transport != MCPStdio {
					p.fail(tat+".elicit", "only a stdio server asks the client for input in the middle of a call")
				}
				if !isJSONObject(t.Elicit) {
					p.fail(tat+".elicit", "elicit is the params of elicitation/create, such as {\"message\": \"…\", \"requestedSchema\": {…}}")
				}
			}
		}
		uris := map[string]bool{}
		for i, r := range s.Resources {
			rat := fmt.Sprintf("%s.resources[%d]", at, i)
			if r.URI == "" || uris[r.URI] {
				p.fail(rat+".uri", "each resource has its own uri")
			}
			uris[r.URI] = true
			if r.Name == "" {
				p.fail(rat+".name", "a resource has a name")
			}
		}
	}
	p.mcp = servers
	return servers
}

func isJSONObject(raw json.RawMessage) bool {
	var v map[string]any
	return json.Unmarshal(raw, &v) == nil && v != nil
}

func (p *parser) cli(raw json.RawMessage) *CLIScript {
	var entries []json.RawMessage
	if !p.decode("$.cli", raw, &entries) || len(entries) == 0 {
		p.fail("$.cli", "a cli script is a list of steps")
		return nil
	}
	script := &CLIScript{}
	expected, asked, unterminated, stdinEnded := "", false, false, false
	for i, e := range entries {
		at := fmt.Sprintf("$.cli[%d]", i)
		f := p.object(at, e, append(slices.Clone(cliActionKeys), "declared", "unterminated")...)
		if f == nil {
			continue
		}
		var actions []string
		for _, key := range cliActionKeys {
			if _, ok := f[key]; ok {
				actions = append(actions, key)
			}
		}
		if len(actions) != 1 {
			p.fail(at, "a cli step has exactly one of %s", strings.Join(cliActionKeys, ", "))
			continue
		}
		if n := len(script.Steps); n > 0 && script.Steps[n-1].Exit != nil {
			p.fail(at, "nothing follows an exit step")
		}
		if unterminated && slices.Contains([]string{"answer", "emit", "emit_raw", "ask", "cancel"}, actions[0]) {
			p.fail(at, "nothing writes to stdout after an unterminated line")
		}
		var s CLIStep
		value := f[actions[0]]
		vat := at + "." + actions[0]
		switch actions[0] {
		case "expect":
			if p.decode(vat, value, &s.Expect) && !frameKind.MatchString(s.Expect) {
				p.fail(vat, "expect a kind: <type> or <type>/<subtype>, as control_request/initialize, or stdin_end")
			}
			if stdinEnded {
				p.fail(vat, "nothing reads stdin after an expect of stdin_end")
			}
			stdinEnded = s.Expect == ExpectStdinEnd
			expected = s.Expect
		case "sleep":
			var ms int
			if p.decode(vat, value, &ms) {
				if ms <= 0 {
					p.fail(vat, "a sleep is a number of milliseconds above 0")
				}
				s.Sleep = time.Duration(ms) * time.Millisecond
			}
		case "answer":
			s.Answer = p.frame(vat, value, "control_response")
			if !strings.HasPrefix(expected, "control_request/") {
				p.fail(vat, "an answer follows an expect of a control_request")
			}
		case "emit":
			s.Emit = p.frame(vat, value, "")
		case "emit_raw":
			s.EmitRaw = p.rawLine(vat, value)
		case "ask":
			s.Ask = p.frame(vat, value, "control_request")
			asked = true
		case "cancel":
			s.Cancel = p.flag(vat, value)
			if !asked {
				p.fail(vat, "a cancel follows an ask")
			}
		case "ignore_eof":
			s.IgnoreEOF = p.flag(vat, value)
		case "ignore_sigterm":
			s.IgnoreSigterm = p.flag(vat, value)
		case "stderr":
			p.decode(vat, value, &s.Stderr)
		case "exit":
			var code int
			if p.decode(vat, value, &code) {
				if code < 0 || code > 255 {
					p.fail(vat, "an exit code is 0 to 255")
				}
				s.Exit = &code
			}
		}
		if u, ok := f["unterminated"]; ok {
			s.Unterminated = p.flag(at+".unterminated", u)
			if actions[0] != "emit" && actions[0] != "emit_raw" {
				p.fail(at+".unterminated", "only an emit or emit_raw step writes an unterminated line")
			}
			unterminated = true
		}
		if d, ok := f["declared"]; ok {
			switch {
			case s.Frame() == nil:
				p.fail(at+".declared", "only a step that writes a frame cites a declaration")
			case p.decode(at+".declared", d, &s.Declared) && len(p.manifest.Rows) > 0 && !p.manifest.Declares(s.Declared):
				p.fail(at+".declared", "%s is not a row of the manifest for SDK %s", s.Declared, p.manifest.SDK)
			}
		}
		script.Steps = append(script.Steps, s)
	}
	return script
}

// rawLine reads an emit_raw line: a string, or a list of parts joined into one line, each a string, {"hex": "<bytes>"}
// for bytes JSON text cannot hold, or {"repeat": "<text>", "times": n} for a line too long to commit.
func (p *parser) rawLine(at string, raw json.RawMessage) *string {
	var text string
	if json.Unmarshal(raw, &text) == nil {
		return &text
	}
	var parts []json.RawMessage
	if json.Unmarshal(raw, &parts) != nil {
		p.fail(at, "emit_raw is a string or a list of parts")
		return nil
	}
	var line strings.Builder
	for i, part := range parts {
		pat := fmt.Sprintf("%s[%d]", at, i)
		if json.Unmarshal(part, &text) == nil {
			line.WriteString(text)
			continue
		}
		var piece struct {
			Hex    *string `json:"hex"`
			Repeat *string `json:"repeat"`
			Times  int     `json:"times"`
		}
		if !p.decode(pat, part, &piece) {
			return nil
		}
		switch {
		case piece.Hex != nil && piece.Repeat == nil && piece.Times == 0:
			b, err := hex.DecodeString(*piece.Hex)
			if err != nil {
				p.fail(pat+".hex", "%v", err)
				return nil
			}
			line.Write(b)
		case piece.Repeat != nil && piece.Hex == nil && piece.Times > 0:
			line.WriteString(strings.Repeat(*piece.Repeat, piece.Times))
		default:
			p.fail(pat, "a part is a string, {\"hex\": \"<bytes>\"} or {\"repeat\": \"<text>\", \"times\": <n> above 0}")
			return nil
		}
	}
	text = line.String()
	return &text
}

func (p *parser) frame(at string, raw json.RawMessage, want string) json.RawMessage {
	var frame struct {
		Type string `json:"type"`
	}
	if json.Unmarshal(raw, &frame) != nil || frame.Type == "" {
		p.fail(at, "a frame is a JSON object with a type")
		return nil
	}
	if want != "" && frame.Type != want {
		p.fail(at, "this step writes a %s, not a %s", want, frame.Type)
	}
	return raw
}

func (p *parser) flag(at string, raw json.RawMessage) bool {
	var on bool
	if !p.decode(at, raw, &on) || !on {
		p.fail(at, "write true")
	}
	return on
}

func scenarioName(file string) (family, name string, ok bool) {
	clean := path.Clean(strings.ReplaceAll(file, "\\", "/"))
	name, ok = strings.CutSuffix(path.Base(clean), ".json")
	family = path.Base(path.Dir(clean))
	return family, name, ok && name != "" && family != "." && family != "/"
}

func isLocalPath(name string) bool {
	clean := path.Clean(name)
	return clean == name && !path.IsAbs(clean) && !strings.HasPrefix(clean, "../") && clean != ".."
}

func (p *parser) callbacks(raw json.RawMessage) Callbacks {
	var cb Callbacks
	if raw == nil {
		return cb
	}
	fields := p.object("$.callbacks", raw, "canUseTool", "hooks", "onElicitation", "onUserDialog", "stderr")
	cb.OnElicitation = p.callAnswers("$.callbacks.onElicitation", fields["onElicitation"])
	cb.OnUserDialog = p.callAnswers("$.callbacks.onUserDialog", fields["onUserDialog"])
	if s, ok := fields["stderr"]; ok {
		cb.Stderr = p.flag("$.callbacks.stderr", s)
	}
	if tools, ok := fields["canUseTool"]; ok {
		var entries []json.RawMessage
		p.decode("$.callbacks.canUseTool", tools, &entries)
		for i, e := range entries {
			at := fmt.Sprintf("$.callbacks.canUseTool[%d]", i)
			f := p.object(at, e, "tool", "answer", "wait")
			var a ToolAnswer
			if t, ok := f["tool"]; ok {
				p.decode(at+".tool", t, &a.Tool)
			}
			a.Answer, a.Wait = p.answer(at, f)
			cb.CanUseTool = append(cb.CanUseTool, a)
		}
	}
	if hooks, ok := fields["hooks"]; ok {
		var events map[string][]json.RawMessage
		if p.decode("$.callbacks.hooks", hooks, &events) {
			cb.Hooks = map[string][]HookAnswer{}
		}
		for event, entries := range events {
			at := "$.callbacks.hooks." + event
			if len(p.manifest.Rows) > 0 && !p.manifest.Declares("enum:HookEvent="+event) {
				p.fail(at, "%s is not a HookEvent in SDK %s", event, p.manifest.SDK)
			}
			for i, e := range entries {
				eat := fmt.Sprintf("%s[%d]", at, i)
				f := p.object(eat, e, "matcher", "timeout", "onFailure", "answer", "wait")
				var h HookAnswer
				if m, ok := f["matcher"]; ok {
					p.decode(eat+".matcher", m, &h.Matcher)
				}
				if t, ok := f["timeout"]; ok {
					var timeout int
					if p.decode(eat+".timeout", t, &timeout) {
						h.Timeout = &timeout
					}
				}
				if o, ok := f["onFailure"]; ok && p.decode(eat+".onFailure", o, &h.OnFailure) && h.OnFailure != "continue" && h.OnFailure != "block" {
					p.fail(eat+".onFailure", "onFailure is continue or block")
				}
				h.Answer, h.Wait = p.answer(eat, f)
				cb.Hooks[event] = append(cb.Hooks[event], h)
			}
		}
	}
	return cb
}

func (p *parser) callAnswers(at string, raw json.RawMessage) []CallAnswer {
	if raw == nil {
		return nil
	}
	var entries []json.RawMessage
	p.decode(at, raw, &entries)
	answers := make([]CallAnswer, 0, len(entries))
	for i, e := range entries {
		eat := fmt.Sprintf("%s[%d]", at, i)
		var a CallAnswer
		a.Answer, a.Wait = p.answer(eat, p.object(eat, e, "answer", "wait"))
		answers = append(answers, a)
	}
	return answers
}

func (p *parser) answer(at string, f map[string]json.RawMessage) (json.RawMessage, string) {
	answer, ok := f["answer"]
	if !ok {
		p.fail(at, "every callback entry has an answer; write null for no answer")
	}
	var wait string
	if w, ok := f["wait"]; ok && p.decode(at+".wait", w, &wait) && !labelPattern.MatchString(wait) {
		p.fail(at+".wait", "a wait label is letters, digits, '.', '_' or '-'")
	}
	return answer, wait
}

func (cb Callbacks) waits() map[string]bool {
	waits := map[string]bool{}
	for _, a := range cb.CanUseTool {
		if a.Wait != "" {
			waits[a.Wait] = true
		}
	}
	for _, entries := range cb.Hooks {
		for _, h := range entries {
			if h.Wait != "" {
				waits[h.Wait] = true
			}
		}
	}
	for _, a := range slices.Concat(cb.OnElicitation, cb.OnUserDialog) {
		if a.Wait != "" {
			waits[a.Wait] = true
		}
	}
	return waits
}

func (cb Callbacks) names() []string {
	var names []string
	if len(cb.CanUseTool) > 0 {
		names = append(names, "canUseTool")
	}
	for event := range cb.Hooks {
		names = append(names, event)
	}
	if len(cb.OnElicitation) > 0 {
		names = append(names, "onElicitation")
	}
	if len(cb.OnUserDialog) > 0 {
		names = append(names, "onUserDialog")
	}
	sort.Strings(names)
	return names
}

func (p *parser) query(at string, raw json.RawMessage, index int, cb Callbacks, waits, resolved map[string]bool) QuerySpec {
	var q QuerySpec
	f := p.object(at, raw, "entry", "aborted", "prompt", "startupTimeout", "options", "claim", "steps")
	if f == nil {
		return q
	}
	q.Entry = EntryQuery
	if e, ok := f["entry"]; ok && p.decode(at+".entry", e, &q.Entry) && !slices.Contains([]Entry{EntryQuery, EntryStartup, EntryPrewarm}, q.Entry) {
		p.fail(at+".entry", "entry is query, startup or prewarm")
	}
	if c, ok := f["claim"]; ok != (q.Entry == EntryPrewarm) {
		p.fail(at+".claim", "a prewarm entry, and only it, has the claim's options")
	} else if ok {
		q.Claim = c
		p.claim(at+".claim", c)
	}
	if a, ok := f["aborted"]; ok {
		q.Aborted = p.flag(at+".aborted", a)
	}
	if pr, ok := f["prompt"]; !ok || !p.decode(at+".prompt", pr, &q.Prompt) || (q.Prompt != PromptString && q.Prompt != PromptStream) {
		p.fail(at+".prompt", "prompt is string or stream")
	}
	if t, ok := f["startupTimeout"]; ok {
		var ms int64
		if q.Entry == EntryQuery {
			p.fail(at+".startupTimeout", "only a startup or prewarm entry has a startup timeout")
		} else if p.decode(at+".startupTimeout", t, &ms) {
			d := time.Duration(ms) * time.Millisecond
			q.StartupTimeout = &d
		}
	}
	q.Options = json.RawMessage("{}")
	if o, ok := f["options"]; ok {
		q.Options = o
		p.options(at+".options", o, index)
	}
	var steps []json.RawMessage
	if s, ok := f["steps"]; ok {
		p.decode(at+".steps", s, &steps)
	}
	for i, s := range steps {
		q.Steps = append(q.Steps, p.step(fmt.Sprintf("%s.steps[%d]", at, i), s, index))
	}
	p.checkSteps(at, q, cb, waits, resolved)
	return q
}

func (p *parser) options(at string, raw json.RawMessage, index int) {
	var opts map[string]json.RawMessage
	if !p.decode(at, raw, &opts) {
		return
	}
	family, _, _ := scenarioName(p.file)
	for key, value := range opts {
		switch {
		case slices.Contains(callerOwned, key):
			p.fail(at+"."+key, "the driver sets %s; callbacks come from the scenario's callbacks", key)
		case slices.Contains(spawnOnly, key) && family != "spawn":
			p.fail(at+"."+key, "only spawn scenarios set %s; the orchestrator gives every other run its own", key)
		case key == "spawnClaudeCodeProcess" && string(value) != "true":
			p.fail(at+"."+key, "write true: the driver's hook spawns the CLI and records what the SDK hands it")
		case len(p.manifest.Rows) > 0 && !p.manifest.Declares("member:Options."+key):
			p.fail(at+"."+key, "%s is not a member of Options in SDK %s%s", key, p.manifest.SDK, suggest(key, p.manifest.members("Options")))
		}
		p.sessionRefs(at+"."+key, value, index)
	}
}

func (p *parser) claim(at string, raw json.RawMessage) {
	var opts map[string]json.RawMessage
	if !p.decode(at, raw, &opts) {
		return
	}
	for key := range opts {
		switch {
		case key == "cwd":
			var cwd string
			if !p.decode(at+".cwd", opts[key], &cwd) || !strings.HasPrefix(cwd, "work/") || path.Clean(cwd) != cwd {
				p.fail(at+".cwd", "a claim's cwd is a folder under work/, such as work/sub; without one the driver claims for work/")
			}
		case len(p.manifest.Rows) > 0 && !p.manifest.Declares("member:ClaimOptions."+key):
			p.fail(at+"."+key, "%s is not a member of ClaimOptions in SDK %s%s", key, p.manifest.SDK, suggest(key, p.manifest.members("ClaimOptions")))
		}
	}
}

func (p *parser) sessionRefs(at string, raw json.RawMessage, index int) {
	var v any
	if json.Unmarshal(raw, &v) != nil {
		return
	}
	walkStrings(v, func(s string) {
		if m := sessionRef.FindStringSubmatch(s); m != nil {
			if n, _ := strconv.Atoi(m[1]); n >= index {
				p.fail(at, "%s names query %d, which has not run yet", s, n)
			}
		}
		if m := mcpRef.FindStringSubmatch(s); m != nil {
			if _, ok := p.mcp[m[1]]; !ok {
				p.fail(at, "%s names no server in $.mcp", s)
			}
			p.mcpUsed[m[1]] = true
		}
	})
}

func walkStrings(v any, visit func(string)) {
	switch v := v.(type) {
	case string:
		visit(v)
	case []any:
		for _, e := range v {
			walkStrings(e, visit)
		}
	case map[string]any:
		for _, e := range v {
			walkStrings(e, visit)
		}
	}
}

func (p *parser) step(at string, raw json.RawMessage, index int) StepSpec {
	var s StepSpec
	f := p.object(at, raw, append(slices.Clone(stepActionKeys), "args", "as")...)
	if f == nil {
		return s
	}
	var actions []string
	for _, key := range stepActionKeys {
		if _, ok := f[key]; ok {
			actions = append(actions, key)
		}
	}
	if len(actions) != 1 {
		p.fail(at, "a step has exactly one of %s", strings.Join(stepActionKeys, ", "))
		return s
	}
	if _, ok := f["args"]; ok && actions[0] != "call" {
		p.fail(at+".args", "only a call step has args")
	}
	if _, ok := f["as"]; ok && actions[0] != "call" {
		p.fail(at+".as", "only a call step has as")
	}
	value := f[actions[0]]
	switch actions[0] {
	case "send":
		s.Send = p.send(at+".send", value)
	case "await":
		p.decode(at+".await", value, &s.Await)
	case "call":
		p.decode(at+".call", value, &s.Call)
		if a, ok := f["args"]; ok && p.decode(at+".args", a, &s.Args) {
			for i, arg := range s.Args {
				p.sessionRefs(fmt.Sprintf("%s.args[%d]", at, i), arg, index)
			}
		}
		if a, ok := f["as"]; ok && p.decode(at+".as", a, &s.As) && !labelPattern.MatchString(s.As) {
			p.fail(at+".as", "a call handle is letters, digits, '.', '_' or '-'")
		}
	case "resolve":
		p.decode(at+".resolve", value, &s.Resolve)
	case "release":
		if p.decode(at+".release", value, &s.Release) && s.Release == "" {
			p.fail(at+".release", "release names a hold")
		}
	case "pause", "resume":
		var on bool
		if !p.decode(at+"."+actions[0], value, &on) || !on {
			p.fail(at+"."+actions[0], "write %s: true", actions[0])
		}
		s.Pause, s.Resume = actions[0] == "pause", actions[0] == "resume"
	case "end":
		if p.decode(at+".end", value, &s.End) && !slices.Contains([]EndKind{EndInput, EndClose, EndAbort, EndReturn, EndThrow}, s.End) {
			p.fail(at+".end", "end is input, close, abort, return or throw")
		}
	case "spare":
		if p.decode(at+".spare", value, &s.Spare) && s.Spare != SpareClaim && s.Spare != SpareClose {
			p.fail(at+".spare", "spare is claim or close")
		}
	case "kill":
		if p.decode(at+".kill", value, &s.Kill) && s.Kill != "SIGTERM" && s.Kill != "SIGKILL" {
			p.fail(at+".kill", "kill is SIGTERM or SIGKILL")
		}
	}
	return s
}

func (p *parser) send(at string, raw json.RawMessage) *Send {
	var text string
	if json.Unmarshal(raw, &text) == nil {
		return &Send{Text: text}
	}
	f := p.object(at, raw, sendKeys...)
	if item, ok := f["item"]; ok {
		if len(f) != 1 {
			p.fail(at, "an item is sent as it is, with no other key")
		}
		return &Send{Item: item}
	}
	_, hasText := f["text"]
	_, hasContent := f["content"]
	if hasText == hasContent {
		p.fail(at, "a sent message has text or content")
	}
	if pr, ok := f["priority"]; ok {
		var priority string
		if p.decode(at+".priority", pr, &priority) && priority != "now" && priority != "next" && priority != "later" {
			p.fail(at+".priority", "priority is now, next or later")
		}
	}
	return &Send{Message: raw}
}

func (p *parser) checkSteps(at string, q QuerySpec, cb Callbacks, waits, resolved map[string]bool) {
	steps := q.Steps
	if q.Prompt == PromptString {
		if len(steps) == 0 || steps[0].Send == nil || steps[0].Send.Message != nil {
			p.fail(at+".steps", "a string prompt's first step sends the prompt as a string")
			return
		}
		steps = steps[1:]
	}
	offset := len(q.Steps) - len(steps)
	handles := map[string]bool{}
	paused, ended := false, false
	claimsAtAStep := q.Entry == EntryPrewarm && slices.ContainsFunc(steps, func(s StepSpec) bool { return s.Spare != "" })
	queried := !claimsAtAStep
	for i, s := range steps {
		sat := fmt.Sprintf("%s.steps[%d]", at, i+offset)
		if ended && s.Await == "" && s.Call == "" && s.Spare == "" && s.Kill == "" {
			p.fail(sat, "after an end step a query only awaits, calls methods, acts on its spare or kills the CLI")
		}
		readsQuery := s.Call != "" || s.End != "" || s.Pause || s.Resume || (s.Await != "" && !strings.HasPrefix(s.Await, "spare:"))
		if readsQuery && !queried {
			p.fail(sat, "a prewarm entry with spare steps has a query only after its spare claim step")
		}
		switch {
		case s.Spare != "":
			if q.Entry != EntryPrewarm {
				p.fail(sat+".spare", "only a prewarm entry has a spare")
			}
			queried = queried || s.Spare == SpareClaim
		case s.Await == "spare:exited":
			if q.Entry != EntryPrewarm {
				p.fail(sat+".await", "only a prewarm entry has a spare")
			}
		case s.Send != nil:
			if q.Prompt == PromptString {
				p.fail(sat, "a string prompt sends nothing after its prompt; use prompt stream")
			}
		case s.Await != "":
			p.checkAwait(sat, s.Await, cb, handles, paused)
		case s.Call != "":
			switch {
			case s.Call == "close":
				p.fail(sat+".call", "close a query with end close")
			case len(p.manifest.Rows) > 0 && !p.manifest.Declares("member:Query."+s.Call):
				p.fail(sat+".call", "%s is not a member of Query in SDK %s%s", s.Call, p.manifest.SDK, suggest(s.Call, p.manifest.members("Query")))
			}
			if s.As != "" {
				if handles[s.As] {
					p.fail(sat+".as", "the handle %q is already taken", s.As)
				}
				handles[s.As] = true
			}
		case s.Resolve != "":
			if !waits[s.Resolve] {
				p.fail(sat+".resolve", "no callback entry or MCP server waits on %q", s.Resolve)
			}
			resolved[s.Resolve] = true
		case s.Pause:
			paused = true
		case s.Resume:
			if !paused {
				p.fail(sat, "resume follows a pause")
			}
			paused = false
		case s.End != "":
			if ended {
				p.fail(sat, "a query ends once")
			}
			if s.End == EndInput || s.End == EndThrow {
				if q.Prompt != PromptStream {
					p.fail(sat, "only a stream prompt has an input to end")
				}
			}
			ended = true
		}
	}
	if q.Prompt == PromptStream && !ended && queried {
		p.fail(at+".steps", "a stream prompt ends with an end step, or the query never finishes")
	}
}

func (p *parser) checkAwait(at, kind string, cb Callbacks, handles map[string]bool, paused bool) {
	readsMessages := kind == "result" || kind == "end" || kind == "error" || strings.HasPrefix(kind, "message:")
	switch {
	case readsMessages && paused:
		p.fail(at, "%s cannot arrive while the message stream is paused; resume first", kind)
	case kind == "result" || kind == "end" || kind == "error":
	case messageAwait.MatchString(kind):
	case strings.HasPrefix(kind, "callback:") || strings.HasPrefix(kind, "abort:"):
		_, name, _ := strings.Cut(kind, ":")
		if !slices.Contains(cb.names(), name) {
			p.fail(at, "%s needs callbacks for %s; this scenario has %v", kind, name, cb.names())
		}
	case strings.HasPrefix(kind, "call:"):
		if !handles[strings.TrimPrefix(kind, "call:")] {
			p.fail(at, "%s names no earlier call handle", kind)
		}
	case strings.HasPrefix(kind, "mcp:"):
		name, method, _ := strings.Cut(strings.TrimPrefix(kind, "mcp:"), "/")
		if s, ok := p.mcp[name]; !ok || s.Transport != MCPSDK || s.CreateSdkMcpServer || method == "" {
			p.fail(at, "%s: await mcp:<server>/<method> on an sdk server the driver builds, not one built with createSdkMcpServer", kind)
		}
	default:
		p.fail(at, "await %q: await result, end, error, message:<type>[/<subtype>], callback:<name>, abort:<name>, call:<handle>, mcp:<server>/<method> or, in a prewarm entry, spare:exited", kind)
	}
}

func suggest(name string, candidates []string) string {
	best, bestDistance := "", len(name)/2+1
	for _, c := range candidates {
		if d := editDistance(strings.ToLower(name), strings.ToLower(c)); d < bestDistance {
			best, bestDistance = c, d
		}
	}
	if best == "" {
		return ""
	}
	return "; did you mean " + best + "?"
}

func editDistance(a, b string) int {
	row := make([]int, len(b)+1)
	for j := range row {
		row[j] = j
	}
	for i := 1; i <= len(a); i++ {
		prev := row[0]
		row[0] = i
		for j := 1; j <= len(b); j++ {
			cur := row[j]
			cost := 1
			if a[i-1] == b[j-1] {
				cost = 0
			}
			row[j] = min(row[j]+1, row[j-1]+1, prev+cost)
			prev = cur
		}
	}
	return row[len(b)]
}
