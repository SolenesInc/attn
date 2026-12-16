package opencode

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
)

// callCleanupLimit is a tripwire on deleting a model call's conversation: a live 2.5.1 server deleted one in 10 ms.
const callCleanupLimit = 5 * time.Second

// Run answers one prompt on the machine's server, which carries no MCP server for a conversation to wait on, in a
// conversation of its own that allows no tool and that it deletes once the answer, a failure or the caller's leaving
// ends the call. The machine's server shares the profiles' executable and sign-ins.
func (a adapter) Run(ctx context.Context, req harness.OneShotRequest) (harness.OneShotResult, error) {
	model, err := pinnedModel(req.Model, req.Effort)
	if err != nil {
		return harness.OneShotResult{}, err
	}
	defer a.r.hold(machineScope)()
	at, err := a.r.ensure(ctx, machineScope, "", "")
	if err != nil {
		return harness.OneShotResult{}, err
	}
	dir := req.Dir
	if dir == "" {
		dir = filepath.Join(a.r.profileDir(machineScope), "calls")
		if err := os.MkdirAll(dir, 0o700); err != nil {
			return harness.OneShotResult{}, fmt.Errorf("create the folder model calls run in: %w", err)
		}
	}
	return answer(ctx, at, model, filepath.Clean(dir), req)
}

func answer(ctx context.Context, at endpoint, model *modelRef, dir string, req harness.OneShotRequest) (harness.OneShotResult, error) {
	id, err := callID()
	if err != nil {
		return harness.OneShotResult{}, err
	}
	defer func() {
		cleanup, cancel := context.WithTimeout(context.WithoutCancel(ctx), callCleanupLimit)
		defer cancel()
		_ = at.deleteSession(cleanup, id)
	}()
	created, err := at.createSession(ctx, createSession{ID: id, Location: location{Directory: dir}, Model: model, Metadata: map[string]string{"attn": "model call"}, Permissions: everything("deny")})
	if err != nil {
		return harness.OneShotResult{}, fmt.Errorf("open the call's OpenCode conversation: %w", err)
	}
	out, err := at.generate(ctx, created.ID, prompt(req))
	if err != nil {
		if ctx.Err() != nil {
			return harness.OneShotResult{}, ctx.Err()
		}
		return harness.OneShotResult{FailureOutput: err.Error()}, errors.New(headless.ClassifyFailure(err.Error()))
	}
	result := harness.OneShotResult{Text: strings.TrimSpace(out.Text), Usage: harness.OneShotUsage{
		In:        int(out.Tokens.Input + out.Tokens.Cache.Read + out.Tokens.Cache.Write),
		Out:       int(out.Tokens.Output + out.Tokens.Reasoning),
		CacheRead: int(out.Tokens.Cache.Read), CacheWrite: int(out.Tokens.Cache.Write),
		CostUSD: out.Cost,
		Turns:   1,
	}}
	if m := created.Model; m != nil {
		result.Model = m.ProviderID + "/" + m.ID
	}
	return result, nil
}

// prompt puts the call's instructions before its input: a 2.5.1 conversation answers under OpenCode's own agent
// instructions, which outweigh instructions given as an earlier message.
func prompt(req harness.OneShotRequest) string {
	if system := strings.TrimSpace(req.System); system != "" {
		return system + "\n\n" + req.Input
	}
	return req.Input
}

// callID names a model call's conversation: OpenCode takes an id of its own form, ses_ and 26 characters.
func callID() (string, error) {
	var b [11]byte
	if _, err := rand.Read(b[:]); err != nil {
		return "", err
	}
	return "ses_attncall" + hex.EncodeToString(b[:])[:18], nil
}
