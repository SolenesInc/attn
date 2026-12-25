package chat

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"maps"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/setting"
)

type Convergence uint8

const (
	Converged Convergence = iota
	Converging
	InjectPrompt
	RestartWhenIdle
)

type Drift struct {
	Model        bool
	Effort       bool
	Instructions bool
	Tools        bool
}

func (d Drift) Any() bool {
	return d.Model || d.Effort || d.Instructions || d.Tools
}

type ReconcilePlan struct {
	Action              Convergence
	Instructions        string
	InstructionsVersion int
}

func (s *Step) Reconcile(hasInput, isCompact bool, converge func(Drift) (ReconcilePlan, error)) (ReconcilePlan, error) {
	if s.Switching() {
		if !s.Ending() {
			s.Stop()
		}
		return ReconcilePlan{Action: RestartWhenIdle}, nil
	}
	if s.Ending() {
		return ReconcilePlan{Action: RestartWhenIdle}, nil
	}
	drift := Drift{
		Model:        s.Desired.Model != "" && s.Desired.Model != s.Applied.Model,
		Effort:       s.Desired.Effort != "" && s.Desired.Effort != s.Applied.Effort,
		Instructions: !s.Applied.Instructed || s.Desired.InstructionsVersion != s.Applied.InstructionsVersion,
		Tools:        s.Desired.ToolsHash != s.Applied.ToolsHash,
	}
	plan, err := converge(drift)
	if err != nil {
		return plan, err
	}
	switch plan.Action {
	case RestartWhenIdle:
		s.Restart(hasInput)
	case Converged:
		if s.Applied.Agent == s.Agent.ID && s.Applied.Harness == s.Desired.Harness && !drift.Any() && s.Applied.DesiredGen != s.Head.DesiredGen {
			applied := s.Applied
			applied.DesiredGen = s.Head.DesiredGen
			s.SetApplied(applied)
		}
	}
	return plan, nil
}

func (c *Chat) toolsHash(shows string) string {
	exe := strings.TrimSpace(c.h.host.Setting(setting.ChatExecutable.For(c.h.def.ID())))
	tools := c.Tools(shows)
	extraEnv := c.h.def.ExtraEnv(c.h.host.Setting, tools.Attn)
	if exe == "" && len(extraEnv) == 0 && tools.Attn == nil && len(tools.Plugins) == 0 {
		return ""
	}
	h := sha256.New()
	writeField := func(k, v string) {
		fmt.Fprintf(h, "%s=%d:%s\n", k, len(v), v)
	}
	writeField("exe", exe)
	for i, env := range extraEnv {
		writeField(fmt.Sprintf("env.%d", i), env)
	}
	if tools.Attn != nil {
		writeField("attn.name", tools.Attn.Name)
		writeField("attn.url", tools.Attn.URL)
		writeField("attn.cred", tools.Attn.Credential)
		writeField("attn.map", tools.Attn.Instructions)
		writeField("attn.launch_map", tools.LaunchMap)
	}
	for _, srv := range tools.Plugins {
		writeField("plugin.name", srv.Name)
		if srv.URL != "" {
			writeField("plugin.url", srv.URL)
			for _, k := range slices.Sorted(maps.Keys(srv.Headers)) {
				writeField("plugin.header."+k, srv.Headers[k])
			}
			for _, k := range slices.Sorted(maps.Keys(srv.ExpandedHeaders)) {
				writeField("plugin.header.expanded."+k, srv.ExpandedHeaders[k])
			}
		} else {
			writeField("plugin.cmd", srv.Command)
			for i, arg := range srv.Args {
				writeField(fmt.Sprintf("plugin.arg.%d", i), arg)
			}
			for _, k := range slices.Sorted(maps.Keys(srv.Env)) {
				writeField("plugin.env."+k, srv.Env[k])
			}
			for _, k := range slices.Sorted(maps.Keys(srv.ExpandedEnv)) {
				writeField("plugin.env.expanded."+k, srv.ExpandedEnv[k])
			}
		}
	}
	return hex.EncodeToString(h.Sum(nil))[:32]
}

func (c *Chat) desiredFrom(head chatlog.Head) chatlog.Desired {
	d := head.Desired
	d.Shows = c.Shows()
	if c.leavesFor(head) != nil {
		return d
	}
	if d.Harness == "" {
		d.Harness = c.h.def.ID()
	}
	if d.Harness == c.h.def.ID() {
		d.InstructionsVersion = c.InstructionsVersion(d.Shows)
		d.ToolsHash = c.toolsHash(d.Shows)
	}
	return d
}

func (c *Chat) syncDesired(ctx context.Context) (chatlog.Head, error) {
	c.syncMu.Lock()
	defer c.syncMu.Unlock()
	for {
		head, err := c.log.Head(ctx)
		if err != nil {
			return chatlog.Head{}, err
		}
		d := c.desiredFrom(head)
		if d == head.Desired {
			return head, nil
		}
		expectedGen := head.DesiredGen
		updated, err := c.log.Commit(ctx, chatlog.Batch{
			Desired:            &d,
			DesiredExpectedGen: &expectedGen,
		})
		if errors.Is(err, chatlog.ErrConflict) {
			continue
		}
		return updated, err
	}
}

func (h *Harness) Sync(ctx context.Context, s harness.SessionID) error {
	c, err := h.heldChat(s)
	if err != nil {
		return err
	}
	if _, err := c.syncDesired(ctx); err != nil {
		return err
	}
	c.clearStartRefusal()
	return nil
}

func (h *Harness) SettingChanged(key string) {
	compactChanged := key == setting.ChatIdleCompactionEnabled.Key || key == setting.ChatIdleCompaction.Key
	desiredChanged := key == setting.ChatExecutable.For(h.def.ID()).Key || h.def.Env != nil
	if !compactChanged && !desiredChanged {
		return
	}
	h.mu.Lock()
	chats := slices.Collect(maps.Values(h.chats))
	h.mu.Unlock()
	ctx := h.host.Life().Context()
	for _, c := range chats {
		if compactChanged {
			c.syncCompactTimer(ctx)
		}
		if desiredChanged {
			c.clearStartRefusal()
			h.host.Life().Go("chatSync", func() {
				_, _ = c.syncDesired(h.host.Life().Context())
			})
		}
	}
}
