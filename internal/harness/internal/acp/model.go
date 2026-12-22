package acp

import (
	"bufio"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"slices"
	"time"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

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

func (h *Harness) model(c config) chatlog.Model {
	return chatlog.Model{Harness: h.def.ID(), ID: c.current(acpconn.CategoryModel), Effort: c.current(acpconn.CategoryThoughtLevel)}
}

func (h *Harness) Models(ctx context.Context, _ string, _ bool) (harness.Models, error) {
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

type probed struct {
	version string
	logins  []acpconn.AuthMethod
	signIn  signIn
	config  config
	efforts map[string][]string
}

type signInState uint8

const (
	signInUnknown signInState = iota
	signedIn
	signedOut
)

type signIn struct {
	state   signInState
	account string
}

// probeTripwire ends a probe whose agent never answers, or never says who is signed in. Receipt (2026-12-20):
// opencode v2.4.5 on a fresh config folder answered 0.86 to 1.11 s after starting, three probes one after another.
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
	cmd.Env = h.agentEnv(executable, launchenv.Agent{}, nil)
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
	p, err := probeSession(stdin, stdout, dir, h.def.Efforts)
	if err != nil && ctx.Err() != nil {
		err = ctx.Err()
	}
	return p, err
}

func probeSession(stdin io.Writer, stdout io.Reader, dir string, source chatdef.EffortSource) (probed, error) {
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
	capabilities := clientCapabilities()
	capabilities.Auth = &acpconn.AuthCapabilities{Terminal: true}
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
	switch source {
	case chatdef.EffortsBySwitching:
		if p.efforts, err = switchedEfforts(call, session.SessionID, p.config); err != nil {
			return probed{}, err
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

func (c config) levels() []string {
	levels := []string{}
	if o := c.option(acpconn.CategoryThoughtLevel); o != nil {
		for _, v := range o.Options {
			levels = append(levels, v.Value)
		}
	}
	return levels
}

func startingEfforts(c config) map[string][]string {
	efforts := map[string][]string{}
	models := c.option(acpconn.CategoryModel)
	if models == nil {
		return efforts
	}
	efforts[c.current(acpconn.CategoryModel)] = c.levels()
	return efforts
}

type caller func(id int64, method string, params any) (acpconn.Message, error)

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

func (h *Harness) catalog(p probed) []protocol.HarnessModel {
	offered := p.config
	models := offered.option(acpconn.CategoryModel)
	if models == nil {
		return []protocol.HarnessModel{}
	}
	effort := offered.current(acpconn.CategoryThoughtLevel)
	current := offered.current(acpconn.CategoryModel)
	list := make([]protocol.HarnessModel, 0, len(models.Options))
	for _, m := range models.Options {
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
			Harness:       h.def.ID(),
			Provider:      h.ProviderID(),
			ID:            m.Value,
			Family:        protocol.Ptr(m.Value),
			Name:          m.Name,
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
