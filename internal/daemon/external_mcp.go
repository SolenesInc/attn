package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/catalog"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/mcpserver"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

const readToolName = "attn_read"

type externalMCPServers struct {
	once    sync.Once
	server  *mcpserver.Server
	script  *mcpserver.Schema
	offered sync.Map
}

func (d *Daemon) externalMCPHandler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !d.on(setting.ExternalMCPEnabled) {
			http.Error(w, "external MCP is disabled", http.StatusNotFound)
			return
		}
		if !d.enrollmentStatus().IsHome() {
			http.Error(w, "external MCP is only served on the home daemon", http.StatusForbidden)
			return
		}
		if r.Header.Get("Origin") != "" {
			http.Error(w, "Origin header is not allowed", http.StatusForbidden)
			return
		}
		call, status, err := d.externalMCPCallFor(r)
		if err != nil {
			if status == http.StatusUnauthorized {
				w.Header().Set("WWW-Authenticate", "Bearer")
			}
			d.logf("external mcp: %s %s refused: %v", r.Method, r.URL.Path, err)
			http.Error(w, err.Error(), status)
			return
		}
		if r.Method == http.MethodPost {
			r.Body = http.MaxBytesReader(w, r.Body, mcpserver.MaxRequestBytes)
			body, err := io.ReadAll(r.Body)
			if err != nil {
				var tooLarge *http.MaxBytesError
				if errors.As(err, &tooLarge) {
					http.Error(w, fmt.Sprintf("request body exceeds %d bytes", mcpserver.MaxRequestBytes), http.StatusRequestEntityTooLarge)
					return
				}
				http.Error(w, fmt.Sprintf("reading the request: %v", err), http.StatusBadRequest)
				return
			}
			if !d.on(setting.ExternalMCPEnabled) {
				http.Error(w, "external MCP is disabled", http.StatusNotFound)
				return
			}
			if !d.enrollmentStatus().IsHome() {
				http.Error(w, "external MCP is only served on the home daemon", http.StatusForbidden)
				return
			}
			if !call.live() {
				w.Header().Set("WWW-Authenticate", "Bearer")
				http.Error(w, "invalid or revoked client token", http.StatusUnauthorized)
				return
			}
			r.Body = io.NopCloser(bytes.NewReader(body))
		}
		server := d.externalMCPServer()
		started := time.Now()
		var releaseClock func()
		method := server.Serve(w, r, externalMCPInstructions, func(ctx context.Context, tool string, arguments, _ json.RawMessage) mcpserver.Result {
			result := d.callExternalMCPTool(ctx, call, tool, arguments)
			if len(call.after) > 0 {
				releaseClock = d.clock.Hold()
			}
			return result
		})
		if method == "initialize" || method == "tools/list" {
			d.logf("external mcp: %s for %s in %s", method, call.who, time.Since(started).Round(time.Microsecond))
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

func (d *Daemon) externalMCPCallFor(r *http.Request) (*agentCall, int, error) {
	scheme, token, _ := strings.Cut(strings.TrimSpace(r.Header.Get("Authorization")), " ")
	token = strings.TrimSpace(token)
	if !strings.EqualFold(scheme, "Bearer") || token == "" {
		return nil, http.StatusUnauthorized, errors.New("no bearer token")
	}
	tokenHash := senderTokenHash(token)
	client, err := d.store.UseClient(tokenHash, string(protocol.ClientKindMcp), d.clock.Wall())
	if err != nil {
		d.logf("external mcp: token lookup: %v", err)
		return nil, http.StatusInternalServerError, errors.New("could not verify client token")
	}
	if client == nil {
		return nil, http.StatusUnauthorized, errors.New("invalid or revoked client token")
	}
	if client.ProfileID == "" {
		return nil, http.StatusUnauthorized, errors.New("client has no bound profile")
	}
	return &agentCall{
		caller: command.Caller{
			Profile:      client.ProfileID,
			Principal:    command.PrincipalClient,
			ClientID:     client.ID,
			ClientName:   client.Name,
			ThroughTools: true,
		},
		who:  "client " + client.Name + " (" + client.ID + ")",
		live: func() bool { return d.externalClientLive(tokenHash) },
	}, 0, nil
}

func (d *Daemon) externalClientLive(tokenHash string) bool {
	if !d.on(setting.ExternalMCPEnabled) {
		return false
	}
	live, err := d.store.ClientTokenLive(tokenHash, string(protocol.ClientKindMcp))
	if err != nil {
		d.logf("external mcp: token recheck: %v", err)
	}
	return err == nil && live
}

func (d *Daemon) externalMCPServer() *mcpserver.Server {
	set := &d.externalMCPSet
	set.once.Do(func() {
		offered := agentToolsCatalog()
		readTool := offered.Read.offered(readToolName)
		readTool.Annotations = &mcpserver.Annotations{Title: offered.Read.Title, ReadOnlyHint: true}

		doDef := scriptToolDefinition{
			Title:       "Run attn commands (external MCP)",
			Description: "Runs a JavaScript script of attn commands allowed for external clients within the client's bound profile, including reads, records, and actions. Use `search(\"...\")` to discover allowed commands, or `skill({command: \"...\"})` to read a command's rules.\n\n" + clientSpeaksAsUser,
			Script:      "the script, in JavaScript",
		}
		doTool := doDef.offered(doToolName)
		doTool.Annotations = &mcpserver.Annotations{Title: doDef.Title, ReadOnlyHint: false}

		skillTool := mcpserver.Tool{
			Name:        "skill",
			Title:       "List external MCP commands and rules",
			Description: "Prints the map of commands available to this external client. Pass `command` to print one allowed command's signature and rules, or a family's signatures.",
			InputSchema: d.clientTools().tools["skill"].def.InputSchema,
			Meta:        claudeCodeMeta,
			Annotations: &mcpserver.Annotations{Title: "List external MCP commands and rules", ReadOnlyHint: true},
		}

		set.script = parsedSchema(readToolName, readTool.InputSchema)
		set.server = mcpserver.New(
			offered.Name+"-external",
			buildinfo.Version,
			[]mcpserver.Tool{readTool, doTool, skillTool},
			d.notServedToClients,
		)
	})
	return set.server
}

const clientSpeaksAsUser = "The agents you message, answer or delegate to read your words as the user's own, approvals included, and attn does not tell them that you wrote them. Say only what the user told you or clearly wants. Before you approve something risky or hard to undo, such as a force-push, a deletion or a deployment, ask the user unless they already decided it."

func externalMCPInstructions() string {
	return "You speak for the user who paired you with attn, in the one profile they paired you with. " + clientSpeaksAsUser + "\n\nThis server serves three tools: `attn_read` (read-only JavaScript scripts), `attn_do` (JavaScript scripts that may read, record, and act), and `skill` (allowed command map and per-command rules). Use `search(\"...\")` inside a script or `skill()` to discover allowed commands."
}

func (d *Daemon) notServedToClients(tool string) string {
	if cmd, ok := d.clientTools().tools[tool]; ok {
		runsIt := doToolName
		if cmd.def.Effect == catalog.EffectRead {
			runsIt = readToolName
		}
		return fmt.Sprintf("attn's commands are functions of a script. Call %[1]s with the script %[2]s({...}); skill({command: %[2]q}) prints its arguments.", runsIt, tool)
	}
	return "attn's external MCP server serves attn_read, attn_do and skill. attn_read runs read-only scripts, attn_do runs scripts that may change state, and skill() prints the allowed commands."
}

func (d *Daemon) callExternalMCPTool(ctx context.Context, call *agentCall, name string, arguments json.RawMessage) mcpserver.Result {
	switch name {
	case readToolName, doToolName:
		if refusal := checkArguments(name, arguments, d.externalMCPSet.script); refusal != nil {
			d.logAgentRefusal(call, name, refusal)
			return refusedResult(refusal)
		}
		var in struct {
			Script string `json:"script"`
		}
		if err := json.Unmarshal(arguments, &in); err != nil {
			refusal := argumentRefusal(name, err.Error())
			d.logAgentRefusal(call, name, refusal)
			return refusedResult(refusal)
		}
		most := catalog.EffectRead
		if name == doToolName {
			most = catalog.EffectAct
		}
		return d.runAgentScript(ctx, call, scriptTool{
			name:     name,
			most:     most,
			external: true,
			offered:  d.clientTools(),
		}, in.Script)
	case "skill":
		text, refusal := d.runExternalSkillJSON(arguments)
		d.logAgentCommand(call, "skill", refusal)
		if refusal != nil {
			return refusedResult(refusal)
		}
		return mcpserver.Result{Content: []mcpserver.Content{mcpserver.Text(text)}}
	default:
		refusal := command.Refuse("not_allowed", "%q is not available on /v1/mcp", name)
		d.logAgentRefusal(call, name, refusal)
		return refusedResult(refusal)
	}
}

func (d *Daemon) runExternalSkillJSON(raw json.RawMessage) (string, *command.Refusal) {
	offered := d.clientTools()
	if refusal := checkArguments("skill", raw, offered.tools["skill"].input); refusal != nil {
		return "", refusal
	}
	var args command.SkillArgs
	if trimmed := bytes.TrimSpace(raw); len(trimmed) > 0 && string(trimmed) != "null" {
		if err := json.Unmarshal(trimmed, &args); err != nil {
			return "", argumentRefusal("skill", err.Error())
		}
	}
	reference, name := strings.TrimSpace(args.Reference), strings.TrimSpace(args.Command)
	switch {
	case name != "" && (args.List || reference != ""):
		return "", command.Usage("pass one of {reference}, {list} and {command}")
	case name != "":
		rules, ok := offered.rules(name)
		if !ok {
			return "", command.Refuse(command.CodeNoSuchCommand, "%s is not a command or a family of commands available to external clients", name)
		}
		return rules, nil
	case args.List && reference != "":
		return "", command.Refuse(command.CodeListAndReference, "{list} and {reference} are mutually exclusive; pass one")
	case args.List:
		return "no bundled references are available to external clients\n", nil
	case reference != "":
		return "", command.Refuse(command.CodeNoSuchReference, "no bundled reference %q is available to external clients", reference)
	default:
		return offered.commandMap(), nil
	}
}

func (offered *offeredTools) commandMap() string {
	var b strings.Builder
	b.WriteString("Commands available to external clients (within your bound profile):\n")
	for _, name := range slices.Sorted(slices.Values(offered.commandNames)) {
		def := offered.tools[name].def
		fmt.Fprintf(&b, "- %s (%s): %s\n", def.Signature, def.Effect, def.Title)
	}
	return b.String()
}
