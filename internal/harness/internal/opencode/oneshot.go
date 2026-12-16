package opencode

import (
	"cmp"
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
)

// callCleanupLimit is a tripwire on deleting a model call's conversation: a live 2.5.1 server deleted one in 10 ms.
const callCleanupLimit = 5 * time.Second

const callPrefix = "ses_attncall"

func (a adapter) Run(ctx context.Context, req harness.OneShotRequest) (harness.OneShotResult, error) {
	model, err := pinnedModel(req.Model, req.Effort)
	if err != nil {
		return harness.OneShotResult{}, err
	}
	profile := cmp.Or(req.Profile, machineScope)
	defer a.r.hold(profile)()
	at, err := a.r.ensure(ctx, profile, "", "")
	if err != nil {
		return harness.OneShotResult{}, err
	}
	dir := req.Dir
	if dir == "" {
		dir = filepath.Join(a.r.profileDir(profile), "calls")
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
	if err := at.archive(ctx, created.ID); err != nil {
		return harness.OneShotResult{}, fmt.Errorf("archive the call's OpenCode conversation: %w", err)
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

func prompt(req harness.OneShotRequest) string {
	if system := strings.TrimSpace(req.System); system != "" {
		return system + "\n\n" + req.Input
	}
	return req.Input
}

func callID() (string, error) {
	var b [11]byte
	if _, err := rand.Read(b[:]); err != nil {
		return "", err
	}
	return callPrefix + hex.EncodeToString(b[:])[:18], nil
}

func sweepCalls(ctx context.Context, at endpoint) error {
	archived, err := at.sessions(ctx, url.Values{"archived": {"true"}})
	if err != nil {
		return err
	}
	for _, conversation := range archived {
		if strings.HasPrefix(conversation.ID, callPrefix) {
			if err := at.deleteSession(ctx, conversation.ID); err != nil {
				return err
			}
		}
	}
	return nil
}
