package daemon

import (
	"bytes"
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"net/http"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/catalog"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/mcpserver"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/script"
	"github.com/victorarias/attn/internal/setting"
)

//go:embed agent_tools_generated.json
var agentToolDefinitions []byte

type agentToolDefinition struct {
	Command     string          `json:"command"`
	Name        string          `json:"name"`
	Title       string          `json:"title"`
	Description string          `json:"description"`
	Tool        bool            `json:"tool"`
	Signature   string          `json:"signature"`
	Effect      catalog.Effect  `json:"effect"`
	External    bool            `json:"external"`
	ClientsOnly bool            `json:"clientsOnly"`
	InputSchema json.RawMessage `json:"inputSchema"`
	Args        map[string]any  `json:"args"`
	Result      any             `json:"result"`
	Setting     string          `json:"setting"`
	Receipt     []string        `json:"receipt"`
	Picture     string          `json:"picture"`
}

type scriptToolDefinition struct {
	Title       string `json:"title"`
	Description string `json:"description"`
	Script      string `json:"script"`
}

const (
	doToolName     = "attn_do"
	recordToolName = "attn_record"
)

type agentCall struct {
	caller command.Caller
	who    string
	after  []func()
	live   func() bool
	named  func(meta json.RawMessage) (command.Caller, string, *command.Refusal)
}

type agentToolServers struct {
	once    sync.Once
	server  *mcpserver.Server
	script  *mcpserver.Schema
	offered sync.Map
}

type offeredTools struct {
	tools        map[string]agentTool
	commandNames []string
	search       *catalog.SearchIndex
}

type agentTool struct {
	def     agentToolDefinition
	input   *mcpserver.Schema
	receipt catalog.Receipt
}

func (d *Daemon) agentToolsHandler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		server := d.agentToolServer()
		call, err := d.agentCallFor(r)
		if err != nil {
			d.logf("agent tools: %s %s refused: %v", r.Method, r.URL.Path, err)
			http.Error(w, err.Error(), http.StatusUnauthorized)
			return
		}
		started := time.Now()
		var releaseClock func()
		method := server.Serve(w, r, d.servedInstructions(r), func(ctx context.Context, tool string, arguments, meta json.RawMessage) mcpserver.Result {
			result := d.callAgentTool(ctx, call, tool, arguments, meta)
			if len(call.after) > 0 {
				releaseClock = d.clock.Hold()
			}
			return result
		})
		if method == "initialize" || method == "tools/list" {
			d.logf("agent tools: %s for %s (session %s) in %s", method, call.who, call.caller.Session, time.Since(started).Round(time.Microsecond))
		}
		if len(call.after) > 0 {
			defer releaseClock()
			_ = http.NewResponseController(w).Flush()
			for _, after := range call.after {
				after()
			}
		}
	})
}

func (d *Daemon) agentCallFor(r *http.Request) (*agentCall, error) {
	scheme, token, _ := strings.Cut(strings.TrimSpace(r.Header.Get("Authorization")), " ")
	if !strings.EqualFold(scheme, "Bearer") || strings.TrimSpace(token) == "" {
		return nil, errors.New("no bearer token")
	}
	call, err := d.agentCaller(strings.TrimSpace(token), r.Header)
	if err != nil {
		return nil, fmt.Errorf("invalid token: %w", err)
	}
	return call, nil
}

func (d *Daemon) agentCaller(token string, header http.Header) (*agentCall, error) {
	key, err := d.agentKey()
	if err != nil {
		return nil, err
	}
	credential, err := key.verify(token)
	if err != nil {
		return nil, err
	}
	caller, who, named, err := d.credentialCaller(credential, header)
	if err != nil {
		return nil, err
	}
	if named != nil {
		return &agentCall{who: who, named: named}, nil
	}
	return &agentCall{caller: caller, who: who}, nil
}

type namedCaller func(meta json.RawMessage) (command.Caller, string, *command.Refusal)

func (d *Daemon) credentialCaller(credential agentCredential, header http.Header) (command.Caller, string, namedCaller, error) {
	if credential.kind == credentialChat {
		session := protocol.SessionID(credential.name)
		if d.store.Get(session) == nil {
			return command.Caller{}, "", nil, fmt.Errorf("chat %s has ended", session)
		}
		return d.sessionCaller(session), "chat " + string(session), nil, nil
	}
	if credential.kind == credentialTerminal {
		terminal := protocol.TerminalID(credential.name)
		_, _, _, resolved := d.resolveCaller(terminal)
		if !resolved && !d.terminalLive(terminal) {
			return command.Caller{}, "", nil, fmt.Errorf("terminal %s has ended", terminal)
		}
		who := "terminal " + string(terminal)
		session := d.sessionInTerminal(terminal)
		if session == "" {
			return command.Caller{Terminal: terminal}, who, nil, nil
		}
		return d.sessionCaller(session), who, nil, nil
	}
	resolver := d.credentialOwner(credential.name)
	if resolver == nil {
		return command.Caller{}, "", nil, fmt.Errorf("attn holds no server at %s", credential.name)
	}
	session, who, perCall, err := resolver.Authenticate(credential.name, header)
	if err != nil {
		return command.Caller{}, "", nil, err
	}
	if perCall {
		return command.Caller{}, who, func(meta json.RawMessage) (command.Caller, string, *command.Refusal) {
			session, who, refusal := resolver.IdentifyCall(credential.name, meta)
			if refusal != nil {
				return command.Caller{}, who, &command.Refusal{Code: refusal.Code, Message: refusal.Message, Fix: refusal.Fix}
			}
			return d.sessionCaller(session), who, nil
		}, nil
	}
	return d.sessionCaller(session), who, nil, nil
}

func (d *Daemon) sessionCaller(session protocol.SessionID) command.Caller {
	c := command.Caller{Session: session}
	if row := d.store.Get(session); row != nil {
		c.Profile = row.ProfileID
	}
	return c
}

type agentToolCatalog struct {
	Name                string                `json:"name"`
	Description         string                `json:"description"`
	Instructions        map[string]string     `json:"instructions"`
	InstructionSettings []string              `json:"instruction_settings"`
	Do                  scriptToolDefinition  `json:"do"`
	Read                scriptToolDefinition  `json:"read"`
	Record              scriptToolDefinition  `json:"record"`
	Tools               []agentToolDefinition `json:"tools"`
}

var agentToolsCatalog = sync.OnceValue(func() agentToolCatalog {
	var catalog agentToolCatalog
	if err := json.Unmarshal(agentToolDefinitions, &catalog); err != nil {
		panic(err)
	}
	return catalog
})

var toolSettings = sync.OnceValue(func() []string {
	return toolCatalog().ToolSettings()
})

func servedToAgents(def agentToolDefinition) bool { return !def.ClientsOnly }

func servedToClients(def agentToolDefinition) bool { return def.External }

func (d *Daemon) offeredTools() *offeredTools {
	return d.offeredFrom(&d.agentToolSet.offered, servedToAgents)
}

func (d *Daemon) clientTools() *offeredTools {
	return d.offeredFrom(&d.externalMCPSet.offered, servedToClients)
}

func (d *Daemon) offeredFrom(built *sync.Map, serves func(agentToolDefinition) bool) *offeredTools {
	on := settingsOn(d, toolSettings())
	key := strings.Join(on, ",")
	if held, ok := built.Load(key); ok {
		return held.(*offeredTools)
	}
	held, _ := built.LoadOrStore(key, newOfferedTools(serves, func(key string) bool { return slices.Contains(on, key) }))
	return held.(*offeredTools)
}

func newOfferedTools(serves func(agentToolDefinition) bool, on func(setting string) bool) *offeredTools {
	offered := &offeredTools{tools: map[string]agentTool{}}
	var docs []catalog.SearchDoc
	for _, def := range agentToolsCatalog().Tools {
		if !serves(def) || def.Setting != "" && !on(def.Setting) {
			continue
		}
		def = def.with(on)
		offered.tools[def.Name] = agentTool{def: def, input: def.parsedInput(), receipt: catalog.ReceiptOf(def.Receipt)}
		offered.commandNames = append(offered.commandNames, def.Name)
		docs = append(docs, def.searchDoc())
	}
	offered.search = catalog.NewSearchIndex(docs)
	return offered
}

func (def agentToolDefinition) with(on func(setting string) bool) agentToolDefinition {
	whole, _ := toolCatalog().Command(def.Command)
	cmd := whole.With(on)
	if len(cmd.Args) == len(whole.Args) {
		return def
	}
	var schema map[string]any
	if err := json.Unmarshal(def.InputSchema, &schema); err != nil {
		panic(fmt.Sprintf("%s: input schema: %v", def.Name, err))
	}
	properties := schema["properties"].(map[string]any)
	args := maps.Clone(def.Args)
	for _, a := range whole.Args {
		if !slices.ContainsFunc(cmd.Args, func(kept catalog.Arg) bool { return kept.Name == a.Name }) {
			delete(properties, a.Name)
			delete(args, a.Name+"?")
		}
	}
	encoded, err := json.Marshal(schema)
	if err != nil {
		panic(fmt.Sprintf("%s: input schema: %v", def.Name, err))
	}
	def.InputSchema, def.Args, def.Signature = encoded, args, toolCatalog().Signature(cmd)
	return def
}

func settingsOn(d *Daemon, keys []string) []string {
	var on []string
	for _, key := range keys {
		if s, _ := setting.Lookup(key); d.on(s) {
			on = append(on, key)
		}
	}
	return on
}

func (d *Daemon) agentToolServer() *mcpserver.Server {
	set := &d.agentToolSet
	set.once.Do(func() {
		offered := agentToolsCatalog()
		tools := []mcpserver.Tool{offered.Record.offered(recordToolName), offered.Do.offered(doToolName)}
		for _, def := range offered.Tools {
			if def.Tool {
				tools = append(tools, def.offered())
			}
		}
		set.script = parsedSchema(recordToolName, tools[0].InputSchema)
		set.server = mcpserver.New(offered.Name, buildinfo.Version, tools, d.notServed)
	})
	return set.server
}

func (d *Daemon) servedInstructions(r *http.Request) func() string {
	if harness.LaunchCarriesMap(r.URL.Query()) {
		return func() string { return "" }
	}
	return d.agentInstructions
}

func (d *Daemon) agentInstructions() string {
	offered := agentToolsCatalog()
	return offered.Instructions[strings.Join(settingsOn(d, offered.InstructionSettings), ",")]
}

func (d *Daemon) notServed(tool string) string {
	if command, ok := d.offeredTools().tools[tool]; ok {
		runsIt := recordToolName
		if command.def.Effect == catalog.EffectAct {
			runsIt = doToolName
		}
		return fmt.Sprintf("attn's commands are functions of a script. Call %[1]s with the script %[2]s({...}); skill({command: %[2]q}) prints its arguments.", runsIt, tool)
	}
	return "attn serves attn_record, attn_do, ask, tell and skill. attn_record and attn_do run a script of attn's commands; skill() prints what attn can do and skill({command: \"seed\"}) a family's functions."
}

func parsedSchema(tool string, raw json.RawMessage) *mcpserver.Schema {
	schema, err := mcpserver.ParseSchema(raw)
	if err != nil {
		panic(fmt.Sprintf("%s: input schema: %v", tool, err))
	}
	return schema
}

func (def agentToolDefinition) parsedInput() *mcpserver.Schema {
	return parsedSchema(def.Name, def.InputSchema)
}

var claudeCodeMeta = map[string]any{"anthropic/alwaysLoad": true, "anthropic/maxResultSizeChars": script.ResultText}

func (def scriptToolDefinition) offered(name string) mcpserver.Tool {
	input, err := json.Marshal(map[string]any{
		"type":                 "object",
		"properties":           map[string]any{"script": map[string]any{"type": "string", "description": def.Script}},
		"required":             []string{"script"},
		"additionalProperties": false,
	})
	if err != nil {
		panic(fmt.Sprintf("%s: input schema: %v", name, err))
	}
	return mcpserver.Tool{
		Name: name, Title: def.Title, Description: def.Description, InputSchema: input, Meta: claudeCodeMeta,
		Annotations: &mcpserver.Annotations{Title: def.Title},
	}
}

func (def agentToolDefinition) offered() mcpserver.Tool {
	return mcpserver.Tool{
		Name: def.Name, Title: def.Title, Description: def.Description, InputSchema: def.InputSchema, Meta: claudeCodeMeta,
		Annotations: &mcpserver.Annotations{Title: def.Title, ReadOnlyHint: def.Effect == catalog.EffectRead},
	}
}

func (d *Daemon) callAgentTool(ctx context.Context, call *agentCall, name string, arguments, meta json.RawMessage) mcpserver.Result {
	refusal := d.refusesAgentCall(call, meta)
	call.caller.ThroughTools = true
	if most, script := scriptToolEffects[name]; refusal == nil && script {
		var in struct {
			Script string `json:"script"`
		}
		if refusal = checkArguments(name, arguments, d.agentToolSet.script); refusal == nil {
			if err := json.Unmarshal(arguments, &in); err == nil {
				return d.runAgentScript(ctx, call, scriptTool{name: name, most: most, offered: d.offeredTools()}, in.Script)
			}
		}
	}
	if refusal != nil {
		d.logAgentRefusal(call, name, refusal)
		return refusedResult(refusal)
	}
	return d.callCommandTool(ctx, call, d.offeredTools().tools[name], arguments)
}

func (d *Daemon) refusesAgentCall(call *agentCall, meta json.RawMessage) *command.Refusal {
	if call.named != nil {
		var refusal *command.Refusal
		if call.caller, call.who, refusal = call.named(meta); refusal != nil {
			return refusal
		}
	}
	if call.caller.Principal == command.PrincipalClient && call.caller.Profile != "" {
		return nil
	}
	if call.caller.Session == "" {
		return &command.Refusal{Code: command.CodeNoSession, Message: call.who + " is not showing a session"}
	}
	return nil
}

func (d *Daemon) callCommandTool(ctx context.Context, call *agentCall, tool agentTool, arguments json.RawMessage) mcpserver.Result {
	refusal := tool.withRules(checkArguments(tool.def.Name, arguments, tool.input))
	var result any
	if refusal == nil {
		result, refusal = d.runAgentCommand(ctx, call.caller, tool.def.Command, arguments)
		refusal = tool.withRules(refusal)
	}
	if then, ok := result.(command.Then); ok {
		result = then.Result
		if then.After != nil {
			call.after = append(call.after, then.After)
		}
	}
	d.logAgentCommand(call, tool.logged(arguments), refusal)
	if refusal != nil {
		return refusedResult(refusal)
	}
	answer := scriptAnswer(tool, result)
	if answer.JSON != "" {
		answer.Text = tool.json(tool.answer(result))
	}
	return mcpserver.Result{Content: []mcpserver.Content{mcpserver.Text(answer.Text)}}
}

func refusedResult(refusal *command.Refusal) mcpserver.Result {
	return mcpserver.Result{IsError: true, Content: []mcpserver.Content{mcpserver.Text(refusalText(refusal))}}
}

const (
	loggedTextChars = 1_000 // The longest of 364 refusals in the agent tools' wire tests was 357.
	loggedReadChars = 200   // The longest arguments of 10,906 reads agents ran on oma in a week were a seed_search query of 144 characters.
)

func (tool agentTool) logged(args json.RawMessage) string {
	if tool.def.Effect == catalog.EffectRead {
		return tool.def.Name + " " + ledgerValue(args, loggedReadChars)
	}
	return tool.def.Name
}

func (d *Daemon) logAgentCommand(call *agentCall, what string, refusal *command.Refusal) {
	if refusal != nil {
		d.logAgentRefusal(call, what, refusal)
		return
	}
	d.logf("agent tools: %s by %s (session %s): ok", what, call.who, call.caller.Session)
}

func (d *Daemon) logAgentRefusal(call *agentCall, what string, refusal *command.Refusal) {
	d.logf("agent tools: %s by %s (session %s): refused %s: %s", what, call.who, call.caller.Session, refusal.Code, cutEnd(toolCatalog().ToolText(refusal.Message), loggedTextChars))
}

func (tool agentTool) json(answer any) string {
	return encodeToolJSON(tool.def.Name, answer)
}

func encodeToolJSON(name string, answer any) string {
	var out strings.Builder
	encoder := json.NewEncoder(&out)
	encoder.SetEscapeHTML(false)
	if err := encoder.Encode(answer); err != nil {
		panic(fmt.Sprintf("%s: result: %v", name, err))
	}
	return strings.TrimSuffix(out.String(), "\n")
}

func (def agentToolDefinition) searchDoc() catalog.SearchDoc {
	family, _, _ := strings.Cut(def.Command, " ")
	return catalog.SearchDoc{
		Name:        def.Name,
		Family:      family,
		Effect:      def.Effect,
		Signature:   def.Signature,
		Summary:     def.Title,
		Description: def.Description,
		Args:        def.searchArgs(),
	}
}

func (def agentToolDefinition) searchArgs() []catalog.SearchArg {
	var schema struct {
		Properties map[string]struct {
			Type        string   `json:"type"`
			Description string   `json:"description"`
			Enum        []string `json:"enum"`
			Items       struct {
				Type string `json:"type"`
			} `json:"items"`
		} `json:"properties"`
		Required []string `json:"required"`
	}
	if err := json.Unmarshal(def.InputSchema, &schema); err != nil {
		panic(fmt.Sprintf("%s: input schema: %v", def.Name, err))
	}
	cmd, _ := toolCatalog().Command(def.Command)
	var args []catalog.SearchArg
	for _, arg := range cmd.Args {
		property, taken := schema.Properties[arg.Name]
		if !taken {
			continue
		}
		kind := property.Type
		if property.Items.Type != "" {
			kind += " of " + property.Items.Type
		}
		args = append(args, catalog.SearchArg{
			Name:     arg.Name,
			Type:     kind,
			Required: slices.Contains(schema.Required, arg.Name),
			Values:   property.Enum,
			Doc:      property.Description,
		})
	}
	return args
}

func (tool agentTool) answer(result any) any {
	if tool.receipt.Whole() {
		return result
	}
	data, err := json.Marshal(result)
	if err != nil {
		panic(fmt.Sprintf("%s: result: %v", tool.def.Name, err))
	}
	var whole any
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.UseNumber()
	if err := decoder.Decode(&whole); err != nil {
		panic(fmt.Sprintf("%s: result: %v", tool.def.Name, err))
	}
	return tool.receipt.Of(whole)
}

func checkArguments(name string, raw json.RawMessage, schema *mcpserver.Schema) *command.Refusal {
	args := map[string]any{}
	if len(bytes.TrimSpace(raw)) > 0 && string(raw) != "null" {
		if err := json.Unmarshal(raw, &args); err != nil {
			return argumentRefusal(name, fmt.Sprintf("arguments must be a JSON object: %v", err))
		}
	}
	if err := schema.Validate(args); err != nil {
		return argumentRefusal(name, err.Error())
	}
	return nil
}

func argumentRefusal(name, message string) *command.Refusal {
	return &command.Refusal{Code: command.CodeUsage, Message: message, Fix: "Call " + name + " with only the arguments it takes, and every one it requires.", Arguments: true}
}

var toolCatalog = sync.OnceValue(func() *catalog.Catalog {
	c, err := catalog.Builtin()
	if err != nil {
		panic(fmt.Sprintf("agent tools: catalog: %v", err))
	}
	return c
})

func refusalText(r *command.Refusal) string {
	text := r.Code + ": " + toolCatalog().ToolText(r.Message)
	if r.Fix != "" {
		text += "\nFix: " + toolCatalog().ToolText(r.Fix)
	}
	return text
}

func (d *Daemon) runAgentCommand(ctx context.Context, caller command.Caller, name string, args json.RawMessage) (any, *command.Refusal) {
	if protocol.CommandRuns[name] == protocol.LocatorHome && !d.enrollmentStatus().IsHome() {
		return d.forwardCommand(ctx, caller, name, args)
	}
	return d.commandLayer().Run(ctx, caller, name, args)
}
