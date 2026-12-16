package acp

import (
	"bufio"
	"cmp"
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"math"
	"os"
	"os/exec"
	"slices"
	"strings"
	"time"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/acpdef"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

// config is an agent's own settings for one session: its config options, as its latest answer named them.
type config []acpconn.ConfigOption

func configOf(raw string) config {
	var c config
	if raw != "" {
		_ = json.Unmarshal([]byte(raw), &c)
	}
	return c
}

func (c config) option(category string) *acpconn.ConfigOption {
	for i := range c {
		if c[i].Category == category {
			return &c[i]
		}
	}
	return nil
}

func (c config) current(category string) string {
	var value string
	if o := c.option(category); o != nil {
		_ = json.Unmarshal(o.CurrentValue, &value)
	}
	return value
}

func (c config) offers(category, value string) bool {
	o := c.option(category)
	return o != nil && slices.ContainsFunc(o.Options, func(v acpconn.ConfigOptionValue) bool { return v.Value == value })
}

// model is what the agent runs on, as a chat's model notice names it: no effort when the agent picks its own.
func (h *Harness) model(c config) chatlog.Model {
	return chatlog.Model{Harness: h.def.ID(), ID: c.current(acpconn.CategoryModel), Effort: named(c.current(acpconn.CategoryThoughtLevel))}
}

// standIn is the value claude-agent-acp 0.115.1 lists for a model or an effort it leaves to Claude Code: its model
// "Default (recommended)", whose description names the listed model it runs, and its effort "Default", which names
// none. No other chat adapter attn downloads lists one.
const standIn = "default"

func named(value string) string {
	if value == standIn {
		return ""
	}
	return value
}

// standsFor is the model the stand-in runs: the one listed under the name its description gives, as it is or with
// the version the agent adds to a name ("Sonnet" for "Sonnet 5.5"). Empty when no one listed model has that name.
func standsFor(models []acpconn.ConfigOptionValue) string {
	i := slices.IndexFunc(models, func(m acpconn.ConfigOptionValue) bool { return m.Value == standIn })
	if i < 0 || models[i].Description == "" {
		return ""
	}
	name := models[i].Description
	var runs []string
	for _, m := range models {
		words := strings.Fields(m.Name)
		if i := slices.IndexFunc(words, isVersion); i >= 0 {
			words = slices.Delete(words, i, i+1)
		}
		if m.Value != standIn && (m.Name == name || strings.Join(words, " ") == name) {
			runs = append(runs, m.Value)
		}
	}
	if len(runs) != 1 {
		return ""
	}
	return runs[0]
}

func isVersion(word string) bool {
	return word != "" && word[0] >= '0' && word[0] <= '9' && strings.Trim(word, "0123456789.") == ""
}

// chatModel is the model of the chat's newest model notice, or nil before its agent first said what it runs on.
func chatModel(ctx context.Context, log *chatlog.Chat) (*chatlog.Model, error) {
	marks, err := log.Marks(ctx, math.MaxInt64)
	if err != nil {
		return nil, err
	}
	var newest *chatlog.Model
	for _, e := range marks.Entries {
		if n, ok := e.Data.(chatlog.Notice); ok && n.Model != nil {
			newest = n.Model
		}
	}
	return newest, nil
}

// Model asks the chat's agent to run its next turn on model and effort: model as its catalog names it, or empty to
// keep the chat's, and an empty effort for the one the agent picks. The chat shows the pick at once, and its next
// input waits until the agent has taken it.
func (h *Harness) Model(ctx context.Context, s harness.SessionID, model, effort string) (string, error) {
	c, err := h.heldChat(s)
	if err != nil {
		return "", err
	}
	head, err := c.log.Head(ctx)
	if err != nil {
		return "", err
	}
	stays := c.leavesFor(head) != nil
	if stays && head.Harness != h.def.ID() {
		return "", switching(s, *head.LeavingFor)
	}
	if head.Harness != h.def.ID() {
		if err := c.claim(ctx); err != nil {
			return "", err
		}
		if head, err = c.log.Head(ctx); err != nil {
			return "", err
		}
		if head.Harness != h.def.ID() {
			return "", c.notHeld(head)
		}
	}
	if offered := configOf(head.AgentConfig); model != "" && offered.option(acpconn.CategoryModel) != nil && !offered.offers(acpconn.CategoryModel, model) {
		return "", fmt.Errorf("%s offers no model %q", h.def.Harness.DisplayName, model)
	}
	now, err := chatModel(ctx, c.log)
	if err != nil {
		return "", err
	}
	if model == "" {
		if now != nil && now.Harness == h.def.ID() {
			model = now.ID
		} else {
			model = configOf(head.AgentConfig).current(acpconn.CategoryModel)
		}
	}
	picked := chatlog.Model{Harness: h.def.ID(), ID: model, Effort: effort, Asked: true}
	if !stays && now != nil && *now == picked {
		return model, nil
	}
	pick, err := pickID()
	if err != nil {
		return "", err
	}
	asked := chatlog.Notice{Event: chatlog.NoticeModel, Author: ptr(author(harness.VoiceUser)), Model: &picked, At: c.now()}
	if now != nil && now.Harness != h.def.ID() {
		asked.Text = switched(now, picked)
	}
	if _, err := c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Add{ID: pick, Data: asked}}, Stays: stays}); err != nil {
		return "", err
	}
	return model, nil
}

func pickID() (string, error) {
	b := make([]byte, 8)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return "model/" + hex.EncodeToString(b), nil
}

// askLaunchModel asks for the model the launch names, or the agent's own when it names none, for a chat that has none
// yet, so the chat names its provider before its agent answers, as a signed-out agent never does: a chat launched
// again keeps the model it was switched to. The notice draws no row, because the person picked the model in an
// earlier chat.
func (h *Harness) askLaunchModel(ctx context.Context, c *chat, req harness.LaunchRequest) error {
	current, err := chatModel(ctx, c.log)
	if err != nil || current != nil {
		return err
	}
	asked := chatlog.Notice{Event: chatlog.NoticeModel, Model: &chatlog.Model{Harness: h.def.ID(), ID: req.Options.Model, Effort: req.Options.Effort, Asked: true}}
	_, err = c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Add{ID: "model/launch/" + req.Lifecycle, Data: asked}}})
	return err
}

// Models are what the harness command offers a new session, read from a session in a scratch folder that never
// takes a turn.
func (h *Harness) Models(ctx context.Context, _ string) (harness.Models, error) {
	p, err := h.probe(ctx)
	if err == nil && p.signIn.state == signedOut && p.config == nil {
		err = errSignIn
	}
	if err != nil {
		return harness.Models{}, fmt.Errorf("ask %s for its models: %w", h.def.Harness.DisplayName, err)
	}
	return harness.Models{List: h.catalog(p), Detail: "Models " + h.def.Harness.DisplayName + " offers a new chat."}, nil
}

var errSignIn = errors.New("it asks you to sign in first")

// probed is what the harness command says of itself and of a new session in a scratch folder that never takes a
// turn.
type probed struct {
	version string
	logins  []acpconn.AuthMethod
	signIn  signIn
	config  config
	// efforts are each model's efforts as the probe learned them: a model absent is unknown, one with no levels has none.
	efforts map[string][]string
}

type signInState uint8

const (
	signInUnknown signInState = iota
	signedIn
	signedOut
)

// signIn is whether the agent says it is signed in, and as whom: by auth/status_update before its session, or by
// refusing the session with auth_required. An agent that does neither leaves it unknown.
type signIn struct {
	state   signInState
	account string
}

// probeTripwire ends a probe whose agent never answers, or never says who is signed in. Receipt (2026-12-09):
// claude-agent-acp 0.115.1 on a fresh config folder said it 899 ms after starting, three probes at once.
const probeTripwire = 30 * time.Second

const probeTimer stepclock.Name = "acp-probe"

func (h *Harness) probe(ctx context.Context) (probed, error) {
	executable, err := h.host.Executable(h.def.ID(), harness.Chat, h.def.Executable, "")
	if err != nil {
		return probed{}, err
	}
	dir, err := os.MkdirTemp("", "attn-acp-probe-")
	if err != nil {
		return probed{}, err
	}
	defer os.RemoveAll(dir)
	cmd := exec.CommandContext(ctx, executable, h.def.Args...)
	cmd.Dir = dir
	cmd.Env = h.agentEnv(executable, launchenv.Agent{})
	cmd.Stderr = io.Discard
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return probed{}, err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return probed{}, err
	}
	if err := cmd.Start(); err != nil {
		return probed{}, fmt.Errorf("start %s: %w", executable, err)
	}
	defer func() {
		_ = stdin.Close()
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
	}()
	tripwire := h.host.Clock().AfterFunc(probeTimer, probeTripwire, func() { _ = cmd.Process.Kill() })
	defer tripwire.Stop()
	logf := func(format string, args ...any) { h.host.Logf("%s: "+format, append([]any{h.def.ID()}, args...)...) }
	p, err := probeSession(stdin, stdout, dir, h.def.SignInStatus, h.def.Efforts, logf)
	if err != nil && ctx.Err() != nil {
		err = ctx.Err()
	}
	return p, err
}

func probeSession(stdin io.Writer, stdout io.Reader, dir string, awaitSignIn bool, source acpdef.EffortSource, logf func(string, ...any)) (probed, error) {
	var p probed
	lines := bufio.NewScanner(stdout)
	lines.Buffer(make([]byte, 0, 64*1024), 16*1024*1024)
	call := func(id int64, method string, params any) (acpconn.Message, error) {
		line, err := json.Marshal(map[string]any{"jsonrpc": "2.0", "id": id, "method": method, "params": params})
		if err != nil {
			return acpconn.Message{}, err
		}
		if _, err := stdin.Write(append(line, '\n')); err != nil {
			return acpconn.Message{}, err
		}
		for lines.Scan() {
			m, err := acpconn.ParseMessage(lines.Bytes())
			if err != nil {
				continue
			}
			if m.IsNotification() && m.Method == acpconn.MethodAuthStatusUpdate {
				p.signIn = signInOf(m.Params)
			}
			if !m.IsResponse() {
				continue
			}
			if n, ok := m.ID.Number(); ok && n == id {
				return m, nil
			}
		}
		return acpconn.Message{}, cmp.Or(lines.Err(), io.ErrUnexpectedEOF)
	}
	capabilities := acpconn.ClientCapabilities{Auth: &acpconn.AuthCapabilities{Terminal: true}}
	if source == acpdef.EffortsInAirMeta {
		capabilities.Meta = &acpconn.Meta{JetBrains: &acpconn.JetBrains{AIR: &acpconn.AIR{Version: 1, Capabilities: []string{}}}}
	}
	init, err := call(1, acpconn.MethodInitialize, acpconn.InitializeParams{ProtocolVersion: acpconn.ProtocolVersion, ClientCapabilities: capabilities, ClientInfo: &acpconn.Implementation{Name: "attn", Version: "1"}})
	if err != nil {
		return probed{}, err
	}
	said, err := acpconn.DecodeResult[acpconn.InitializeResult](init)
	if err != nil {
		return probed{}, err
	}
	if said.AgentInfo != nil {
		p.version = said.AgentInfo.Version
	}
	for _, m := range said.AuthMethods {
		if m.Type == acpconn.AuthTerminal {
			p.logins = append(p.logins, m)
		}
	}
	answer, err := call(2, acpconn.MethodSessionNew, acpconn.NewSessionParams{Cwd: dir, MCPServers: []acpconn.MCPServer{}})
	if err != nil {
		return probed{}, err
	}
	session, err := acpconn.DecodeResult[acpconn.NewSessionResult](answer)
	if refused := (*acpconn.Error)(nil); errors.As(err, &refused) && refused.Code == acpconn.CodeAuthRequired {
		p.signIn = signIn{state: signedOut}
		return p, nil
	}
	if err != nil {
		return probed{}, err
	}
	p.config = config(session.ConfigOptions)
	for awaitSignIn && p.signIn.state == signInUnknown && lines.Scan() {
		if m, err := acpconn.ParseMessage(lines.Bytes()); err == nil && m.IsNotification() && m.Method == acpconn.MethodAuthStatusUpdate {
			p.signIn = signInOf(m.Params)
		}
	}
	switch source {
	case acpdef.EffortsBySwitching:
		if p.efforts, err = switchedEfforts(call, session.SessionID, p.config); err != nil {
			return probed{}, err
		}
	case acpdef.EffortsInAirMeta:
		stated := statedEfforts(p.config, said.Meta.AIR() != nil)
		current := p.config.current(acpconn.CategoryModel)
		p.efforts = startingEfforts(p.config)
		starting, says := stated[current]
		switch {
		case stated == nil:
		case !says:
			maps.Copy(stated, p.efforts)
			p.efforts = stated
		case slices.Equal(starting, p.efforts[current]):
			p.efforts = stated
		default:
			logf("agent version %q states the efforts %q for its starting model %s, whose thought_level offers %q: every other model's efforts are unknown", p.version, stated[current], current, p.efforts[current])
		}
	default:
		p.efforts = map[string][]string{}
		if models := p.config.option(acpconn.CategoryModel); models != nil {
			for _, m := range models.Options {
				p.efforts[m.Value] = []string{}
			}
		}
	}
	return p, nil
}

// levels are the efforts the config's thought_level offers, without the stand-in: none without a thought_level.
func (c config) levels() []string {
	levels := []string{}
	if o := c.option(acpconn.CategoryThoughtLevel); o != nil {
		for _, v := range o.Options {
			if v.Value != standIn {
				levels = append(levels, v.Value)
			}
		}
	}
	return levels
}

// startingEfforts are the efforts a session offers on the model it starts on, also under the model a stand-in runs.
func startingEfforts(c config) map[string][]string {
	efforts := map[string][]string{}
	models := c.option(acpconn.CategoryModel)
	if models == nil {
		return efforts
	}
	current := c.current(acpconn.CategoryModel)
	efforts[current] = c.levels()
	if runs := standsFor(models.Options); current == standIn && runs != "" {
		efforts[runs] = efforts[current]
	}
	return efforts
}

type caller func(id int64, method string, params any) (acpconn.Message, error)

// switchedEfforts sets the session to each model it lists in turn and reads the efforts each answer offers. A model
// the agent refuses to switch to stays unknown.
func switchedEfforts(call caller, session string, c config) (map[string][]string, error) {
	efforts := startingEfforts(c)
	models := c.option(acpconn.CategoryModel)
	if models == nil {
		return efforts, nil
	}
	id := int64(2)
	for _, m := range models.Options {
		if _, learned := efforts[m.Value]; learned {
			continue
		}
		id++
		answer, err := call(id, acpconn.MethodSetConfigOption, acpconn.SetConfigOptionParams{SessionID: session, ConfigID: models.ID, Value: m.Value})
		if err != nil {
			return nil, err
		}
		if switched, err := acpconn.DecodeResult[acpconn.SetConfigOptionResult](answer); err == nil {
			efforts[m.Value] = config(switched.ConfigOptions).levels()
		}
	}
	return efforts, nil
}

// statedEfforts are the efforts the agent states on each model option under AIR, none where a model states none, or
// nil when the agent did not confirm AIR or states no option's efforts. A stand-in that states none is not stated:
// claude-agent-acp 0.115.1 states the stand-in's efforts only when it lists the model the stand-in runs.
func statedEfforts(c config, confirmed bool) map[string][]string {
	models := c.option(acpconn.CategoryModel)
	if !confirmed || models == nil {
		return nil
	}
	stated, stating := map[string][]string{}, false
	for _, m := range models.Options {
		switch air := m.Meta.AIR(); {
		case air != nil && air.ReasoningEfforts != nil:
			stated[m.Value], stating = slices.Clone(air.ReasoningEfforts.Values), true
		case m.Value != standIn:
			stated[m.Value] = []string{}
		}
	}
	if !stating {
		return nil
	}
	return stated
}

func signInOf(params json.RawMessage) signIn {
	var update acpconn.AuthStatusUpdate
	if json.Unmarshal(params, &update) != nil {
		return signIn{}
	}
	switch update.State {
	case acpconn.AuthAuthenticated:
		in := signIn{state: signedIn}
		for _, a := range update.Accounts {
			if a.Active {
				in.account = a.Label
			}
		}
		return in
	case acpconn.AuthUnauthenticated:
		return signIn{state: signedOut}
	}
	return signIn{}
}

// catalog is each model a session offers, with the efforts the probe learned it offers, and the model and effort a new
// session runs marked as the defaults. The stand-in model is an alias of the model it runs, or named after what it runs
// when no listed model is that one; the stand-in effort is no level, and marks no default.
func (h *Harness) catalog(p probed) []protocol.HarnessModel {
	offered := p.config
	models := offered.option(acpconn.CategoryModel)
	if models == nil {
		return []protocol.HarnessModel{}
	}
	effort := named(offered.current(acpconn.CategoryThoughtLevel))
	runs := standsFor(models.Options)
	current := offered.current(acpconn.CategoryModel)
	if current == standIn && runs != "" {
		current = runs
	}
	list := make([]protocol.HarnessModel, 0, len(models.Options))
	for _, m := range models.Options {
		name, aliasOf := m.Name, ""
		if m.Value == standIn {
			aliasOf = runs
			if runs == "" && m.Description != "" {
				name = m.Description
			}
		}
		levels, known := p.efforts[m.Value]
		support := protocol.ModelCapabilitySupportUnknown
		switch {
		case known && len(levels) > 0:
			support = protocol.ModelCapabilitySupportSupported
		case known:
			support = protocol.ModelCapabilitySupportUnsupported
		}
		starting := ""
		if m.Value == current {
			starting = effort
		}
		list = append(list, protocol.HarnessModel{
			Default:       optionalTrue(m.Value == current),
			AliasOf:       optional(aliasOf),
			Harness:       h.def.ID(),
			Provider:      h.providerID(),
			ID:            m.Value,
			Family:        protocol.Ptr(m.Value),
			Name:          name,
			Description:   m.Description,
			EffortSupport: support,
			EffortLevels:  append([]string{}, levels...),
			DefaultEffort: optional(starting),
			Access:        protocol.ModelCapabilitySupportSupported,
			OneShot:       protocol.ModelCapabilitySupportUnsupported,
		})
	}
	return list
}

func optionalTrue(b bool) *bool {
	if !b {
		return nil
	}
	return &b
}

func optional(s string) *string {
	if s == "" {
		return nil
	}
	return &s
}
