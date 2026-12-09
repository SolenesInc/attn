// Package sigma is the Sigma harness: attn's adapter for Sigma and its app server.
package sigma

import (
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/effectrpc"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/appserver"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/transcript"
)

const id = "sigma"

// conversationStartLimit bounds a launch's wait for its server and its conversation. Measured 2026-11-30, Sigma 0.1.0:
// a cold server answered its socket after 0.9–2.4 s and conversation/start took 1–33 ms.
const conversationStartLimit = 30 * time.Second

//go:embed logo.svg
var logo string

// Harness is Sigma, always linked to its app server.
type Harness struct {
	host harness.Host
	link *appserver.Link
	appserver.Chats
	appserver.Accounts
}

// New binds Sigma's server on servers and returns its harness.
func New(host harness.Host, servers *appserver.Client) *Harness {
	h := &Harness{host: host, Chats: servers.Chats(), Accounts: servers.Accounts(id)}
	declaration := serverDeclaration()
	binding := appserver.Binding{Agent: id, Declaration: &declaration, DisplayName: func() string { return displayName }, Enabled: h.enabled}
	if err := servers.Bind(binding, nil); err != nil {
		host.Logf("link the %s server: %v", id, err)
	}
	h.link = servers.Link(id)
	return h
}

func (h *Harness) enabled() bool { return setting.ParseBool(h.host.Setting(setting.SigmaEnabled)) }

func (h *Harness) Facts() harness.Facts {
	facts := Facts()
	facts.ServerTerminal = h.link.ServerTerminal
	return facts
}

func (*Harness) Terminal(harness.TerminalID, harness.TerminalEvent) {}

func (h *Harness) Conversation(facts harness.SessionFacts) harness.Conversation {
	if facts.Lifetime == harness.InServer {
		return h.link.Conversation(facts)
	}
	return harness.TypedConversation(harness.NoCompaction(id))
}

func (h *Harness) Plan(req harness.LaunchRequest) (harness.Planned, error) {
	return harness.Planned{Lifetime: harness.InServer, Conversation: harness.ConversationIs(conversationOf(req))}, nil
}

func conversationOf(req harness.LaunchRequest) string {
	if req.Conversation != "" {
		return req.Conversation
	}
	return string(req.Session)
}

// Launch starts the session's conversation on Sigma's server, or finds it there when it already started, and runs nothing.
func (h *Harness) Launch(ctx context.Context, req harness.LaunchRequest) (harness.Command, error) {
	if err := h.link.Launch(req); err != nil {
		return harness.Command{}, err
	}
	ctx, cancel := context.WithTimeout(ctx, conversationStartLimit)
	defer cancel()
	conversation := conversationOf(req)
	if err := h.link.Call(ctx, "conversation/start", h.conversationStart(req, conversation), nil); err != nil {
		return harness.Command{}, fmt.Errorf("start Sigma conversation %s: %w", conversation, err)
	}
	if prompt := strings.TrimSpace(req.InitialPrompt); prompt != "" {
		submit := map[string]any{"conversation": conversation, "requestId": string(req.Session) + ":" + req.Lifecycle, "author": h.link.Author(harness.VoiceUser), "text": req.InitialPrompt}
		if err := h.link.Call(ctx, "conversation/submit", submit, nil); err != nil {
			return harness.Command{}, fmt.Errorf("submit the first prompt to Sigma conversation %s: %w", conversation, err)
		}
	}
	return harness.Command{}, nil
}

type conversationStart struct {
	ID           string            `json:"id"`
	Cwd          string            `json:"cwd"`
	Author       appserver.Author  `json:"author"`
	Approvals    string            `json:"approvals,omitempty"`
	Provider     string            `json:"provider,omitempty"`
	Model        string            `json:"model,omitempty"`
	Effort       string            `json:"effort,omitempty"`
	Instructions string            `json:"instructions,omitempty"`
	MCPServers   []conversationMCP `json:"mcpServers,omitempty"`
	Target       string            `json:"target,omitempty"`
}

type conversationMCP struct {
	Name        string `json:"name"`
	Description string `json:"description"`
}

func (h *Harness) conversationStart(req harness.LaunchRequest, conversation string) conversationStart {
	auto, model, effort := req.Options.Yolo || req.Options.AutoApprove, req.Options.Model, req.Options.Effort
	if unattended := req.Unattended; !unattended.IsZero() {
		auto, model, effort = true, unattended.Model, unattended.Effort
	}
	start := conversationStart{ID: conversation, Cwd: req.Dir, Author: h.link.Author(harness.VoiceUser), Effort: strings.TrimSpace(effort), Target: req.Options.Target}
	if auto {
		start.Approvals = "auto"
	}
	start.Provider, start.Model = splitModel(model)
	guidance := req.Guidance
	tools := h.link.SharedTools()
	guidance.AgentTools = tools != nil
	instructions := guidance.Instructions()
	if tools != nil {
		start.MCPServers = append(start.MCPServers, conversationMCP{Name: tools.Name, Description: tools.Description})
		instructions = strings.TrimSpace(instructions + "\n\n" + tools.Instructions)
	}
	for _, srv := range h.link.SharedPluginMCPServers() {
		start.MCPServers = append(start.MCPServers, conversationMCP{Name: srv.Name, Description: srv.Description})
	}
	start.Instructions = instructions
	return start
}

func (*Harness) Start(context.Context) error { return nil }

func (h *Harness) Recover(ctx context.Context, point harness.RecoverPoint) {
	h.link.Recover(ctx, point)
}

func (*Harness) SettingChanged(string) {}

func (h *Harness) Released(string) { h.link.Release() }

func (*Harness) Stop() {}

func (h *Harness) Health(context.Context) harness.Health {
	return h.host.ExecutableHealth(h.Facts(), h.enabled())
}

func (h *Harness) Conversations() harness.ConversationStore { return h }

func (h *Harness) Admit(ref harness.ConversationRef) error { return h.link.Admit(ref) }

func (h *Harness) Check(_ context.Context, refs []harness.ConversationRef) map[harness.ConversationRef]harness.Availability {
	return h.link.ConversationsResumable(refs)
}

func (*Harness) Prepare(_ context.Context, ref harness.ConversationRef) (bool, error) {
	return ref.ID != "", nil
}

func (h *Harness) End(_ context.Context, e harness.Ending) {
	h.link.SessionClosed(e.Session, e.Profile, e.Released)
}

func (h *Harness) Page(ctx context.Context, ref harness.ConversationRef, cursor string, limit int) (transcript.EventPage, error) {
	if ref.ID == "" {
		return transcript.EventPage{}, harness.ErrTranscriptUnavailable
	}
	return h.link.TranscriptPage(ctx, ref.ID, cursor, limit)
}

func (h *Harness) LastReply(ctx context.Context, ref harness.ConversationRef, max int) (string, error) {
	if ref.ID == "" {
		return "", nil
	}
	message, err := h.link.LastReply(ctx, ref.ID)
	if runes := []rune(message); len(runes) > max {
		message = string(runes[len(runes)-max:])
	}
	return message, err
}

func (h *Harness) Window(ctx context.Context, ref harness.ConversationRef) (harness.AssistantWindow, bool) {
	if ref.ID == "" {
		return harness.AssistantWindow{}, false
	}
	return h.link.AssistantWindow(ctx, ref.ID)
}

func (h *Harness) Activity(ctx context.Context, ref harness.ConversationRef, kind, cursor string) (protocol.TranscriptActivityResult, error) {
	if ref.ID == "" {
		return protocol.TranscriptActivityResult{}, nil
	}
	return h.link.Activity(ctx, ref.ID, kind, cursor)
}

func (h *Harness) Version(harness.ConversationRef) string { return h.link.Version() }

func (*Harness) Locate(ref harness.ConversationRef) string { return ref.Path }

func (*Harness) IDFromPath(string) string { return "" }

type provider struct {
	ID     string `json:"id"`
	Health struct {
		Status string `json:"status"`
	} `json:"health"`
	Ephemeral *bool `json:"ephemeral"`
}

func (h *Harness) Models(ctx context.Context) (harness.Models, error) {
	server := h.link
	models, err := server.Models(ctx, true)
	if err != nil {
		return harness.Models{}, err
	}
	var providers []provider
	if err := server.Call(ctx, "providers/list", appserver.RefreshParams(true), &providers); err != nil {
		return harness.Models{}, err
	}
	byID := map[string]provider{}
	for _, p := range providers {
		byID[p.ID] = p
	}
	for i := range models.List {
		model := &models.List[i]
		provider, listed := byID[model.Provider]
		if !listed {
			continue
		}
		if provider.Health.Status != "ready" {
			model.Access = protocol.ModelCapabilitySupportUnsupported
		}
		if provider.Ephemeral != nil {
			model.OneShot = supportOf(*provider.Ephemeral)
		}
	}
	return models, nil
}

func supportOf(supported bool) protocol.ModelCapabilitySupport {
	if supported {
		return protocol.ModelCapabilitySupportSupported
	}
	return protocol.ModelCapabilitySupportUnsupported
}

type ephemeralRun struct {
	Prompt   string          `json:"prompt"`
	System   string          `json:"system,omitempty"`
	Schema   json.RawMessage `json:"schema,omitempty"`
	Provider string          `json:"provider,omitempty"`
	Model    string          `json:"model,omitempty"`
	Effort   string          `json:"effort,omitempty"`
	MaxTurns int             `json:"maxTurns,omitempty"`
}

type ephemeralAnswer struct {
	Provider string          `json:"provider"`
	Model    string          `json:"model"`
	Text     string          `json:"text"`
	Output   json.RawMessage `json:"output"`
	Turns    int             `json:"turns"`
	Usage    struct {
		Input  int `json:"input"`
		Output int `json:"output"`
		Cost   struct {
			Total float64 `json:"total"`
		} `json:"cost"`
	} `json:"usage"`
}

func (h *Harness) Run(ctx context.Context, req harness.OneShotRequest) (harness.OneShotResult, error) {
	run := ephemeralRun{Prompt: req.Input, System: req.System, Schema: req.Schema, Effort: req.Effort, MaxTurns: req.Bound.MaxTurns}
	run.Provider, run.Model = splitModel(req.Model)
	var answer ephemeralAnswer
	if err := h.link.Call(ctx, "ephemeral/run", run, &answer); err != nil {
		return ephemeralFailure(err)
	}
	return harness.OneShotResult{
		Model:      qualified(answer.Provider, answer.Model),
		Text:       answer.Text,
		Structured: answer.Output,
		Usage:      harness.OneShotUsage{In: answer.Usage.Input, Out: answer.Usage.Output, CostUSD: answer.Usage.Cost.Total, Turns: answer.Turns},
	}, nil
}

func qualified(provider, model string) string {
	if provider == "" {
		return model
	}
	return provider + "/" + model
}

func ephemeralFailure(err error) (harness.OneShotResult, error) {
	var refused *effectrpc.Error
	if !errors.As(err, &refused) {
		return harness.OneShotResult{}, err
	}
	diagnostics := headless.ClassifyFailure(refused.Message)
	return harness.OneShotResult{Diagnostics: diagnostics, FailureOutput: refused.Message}, fmt.Errorf("%s: %s", diagnostics, refused.Message)
}
