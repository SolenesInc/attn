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
	"math"
	"os"
	"os/exec"
	"slices"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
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

// model is what the agent runs on, as a chat's model notice names it.
func (h *Harness) model(c config) chatlog.Model {
	return chatlog.Model{Provider: h.def.Provider.ID, ID: c.current(acpconn.CategoryModel), Effort: c.current(acpconn.CategoryThoughtLevel)}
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
	if offered := configOf(head.AgentConfig); model != "" && offered.option(acpconn.CategoryModel) != nil && !offered.offers(acpconn.CategoryModel, model) {
		return "", fmt.Errorf("%s offers no model %q", h.def.DisplayName, model)
	}
	if model == "" {
		now, err := chatModel(ctx, c.log)
		if err != nil {
			return "", err
		}
		if now != nil {
			model = now.ID
		}
	}
	pick, err := pickID()
	if err != nil {
		return "", err
	}
	asked := chatlog.Notice{Event: chatlog.NoticeModel, Author: ptr(author(harness.VoiceUser)), Model: &chatlog.Model{Provider: h.def.Provider.ID, ID: model, Effort: effort, Asked: true}, At: c.now()}
	if _, err := c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Add{ID: pick, Data: asked}}}); err != nil {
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

// askLaunchModel asks for the model the launch names, for a chat that has none yet: a chat launched again keeps the
// model it was switched to. The notice draws no row, because the person picked the model in an earlier chat.
func (h *Harness) askLaunchModel(ctx context.Context, c *chat, req harness.LaunchRequest) error {
	if req.Options.Model == "" && req.Options.Effort == "" {
		return nil
	}
	current, err := chatModel(ctx, c.log)
	if err != nil || current != nil {
		return err
	}
	asked := chatlog.Notice{Event: chatlog.NoticeModel, Model: &chatlog.Model{Provider: h.def.Provider.ID, ID: req.Options.Model, Effort: req.Options.Effort, Asked: true}}
	_, err = c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Add{ID: "model/launch/" + req.Lifecycle, Data: asked}}})
	return err
}

// Models are what the harness command offers a new session, read from a session in a scratch folder that never
// takes a turn.
func (h *Harness) Models(ctx context.Context) (harness.Models, error) {
	executable, err := h.host.Executable(h.Facts(), "")
	if err != nil {
		return harness.Models{}, err
	}
	dir, err := os.MkdirTemp("", "attn-acp-models-")
	if err != nil {
		return harness.Models{}, err
	}
	defer os.RemoveAll(dir)
	cmd := exec.CommandContext(ctx, executable, h.def.Args...)
	cmd.Dir = dir
	cmd.Env = append(append([]string(nil), h.host.LoginEnv()...), h.def.Env...)
	cmd.Stderr = io.Discard
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return harness.Models{}, err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return harness.Models{}, err
	}
	if err := cmd.Start(); err != nil {
		return harness.Models{}, fmt.Errorf("start %s: %w", executable, err)
	}
	defer func() {
		_ = stdin.Close()
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
	}()
	offered, err := newSessionConfig(stdin, stdout, dir)
	if err != nil && ctx.Err() != nil {
		err = ctx.Err()
	}
	if err != nil {
		return harness.Models{}, fmt.Errorf("ask %s for its models: %w", h.def.DisplayName, err)
	}
	return harness.Models{List: h.catalog(offered), Detail: "Models " + h.def.DisplayName + " offers a new chat."}, nil
}

var errSignIn = errors.New("it asks you to sign in first")

func newSessionConfig(stdin io.Writer, stdout io.Reader, dir string) (config, error) {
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
			if err != nil || !m.IsResponse() {
				continue
			}
			if n, ok := m.ID.Number(); ok && n == id {
				return m, nil
			}
		}
		return acpconn.Message{}, cmp.Or(lines.Err(), io.ErrUnexpectedEOF)
	}
	init, err := call(1, acpconn.MethodInitialize, acpconn.InitializeParams{ProtocolVersion: acpconn.ProtocolVersion, ClientInfo: &acpconn.Implementation{Name: "attn", Version: "1"}})
	if err == nil {
		_, err = acpconn.DecodeResult[acpconn.InitializeResult](init)
	}
	if err != nil {
		return nil, err
	}
	answer, err := call(2, acpconn.MethodSessionNew, acpconn.NewSessionParams{Cwd: dir, MCPServers: []acpconn.MCPServer{}})
	if err != nil {
		return nil, err
	}
	session, err := acpconn.DecodeResult[acpconn.NewSessionResult](answer)
	if refused := (*acpconn.Error)(nil); errors.As(err, &refused) && refused.Code == acpconn.CodeAuthRequired {
		return nil, errSignIn
	}
	return config(session.ConfigOptions), err
}

// catalog is each model a session offers, with the efforts it offers.
func (h *Harness) catalog(offered config) []protocol.HarnessModel {
	models := offered.option(acpconn.CategoryModel)
	if models == nil {
		return []protocol.HarnessModel{}
	}
	support, levels, effort := protocol.ModelCapabilitySupportUnsupported, []string{}, ""
	if o := offered.option(acpconn.CategoryThoughtLevel); o != nil {
		support, effort = protocol.ModelCapabilitySupportSupported, offered.current(acpconn.CategoryThoughtLevel)
		for _, v := range o.Options {
			levels = append(levels, v.Value)
		}
	}
	list := make([]protocol.HarnessModel, 0, len(models.Options))
	for _, m := range models.Options {
		list = append(list, protocol.HarnessModel{
			Harness:       h.def.ID,
			Provider:      h.def.Provider.ID,
			ID:            m.Value,
			Family:        protocol.Ptr(m.Value),
			Name:          m.Name,
			Description:   m.Description,
			EffortSupport: support,
			EffortLevels:  slices.Clone(levels),
			DefaultEffort: optional(effort),
			Access:        protocol.ModelCapabilitySupportSupported,
			OneShot:       protocol.ModelCapabilitySupportUnsupported,
		})
	}
	return list
}

func optional(s string) *string {
	if s == "" {
		return nil
	}
	return &s
}
