package opencode

import (
	"bytes"
	"cmp"
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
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
	at, release, err := a.r.ensureHeld(ctx, profile, "", "")
	if err != nil {
		return harness.OneShotResult{}, err
	}
	defer release()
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
	if schema := bytes.TrimSpace(req.Schema); len(schema) > 0 {
		if structured, ok := extractStructuredJSON(result.Text, schema); ok {
			result.Structured = structured
		}
	}
	return result, nil
}

func prompt(req harness.OneShotRequest) string {
	var parts []string
	if system := strings.TrimSpace(req.System); system != "" {
		parts = append(parts, system)
	}
	if schema := bytes.TrimSpace(req.Schema); len(schema) > 0 {
		parts = append(parts, "Respond with a single JSON value matching this JSON Schema and nothing else (no markdown fences, no commentary):\n"+string(schema))
	}
	parts = append(parts, req.Input)
	return strings.Join(parts, "\n\n")
}

func extractStructuredJSON(text string, schema []byte) (json.RawMessage, bool) {
	wantType := schemaRootType(schema)
	trimmed := strings.TrimSpace(text)
	if raw, ok := matchJSONValue(trimmed, wantType); ok {
		return raw, true
	}
	for rest := trimmed; ; {
		start := strings.Index(rest, "```")
		if start < 0 {
			break
		}
		afterOpen := rest[start+3:]
		nl := strings.IndexByte(afterOpen, '\n')
		if nl < 0 {
			break
		}
		body := afterOpen[nl+1:]
		end := strings.Index(body, "```")
		if end < 0 {
			break
		}
		if raw, ok := matchJSONValue(strings.TrimSpace(body[:end]), wantType); ok {
			return raw, true
		}
		rest = body[end+3:]
	}
	for i := 0; i < len(trimmed); i++ {
		ch := trimmed[i]
		if (wantType == "object" && ch != '{') || (wantType == "array" && ch != '[') || (wantType == "" && ch != '{' && ch != '[') {
			continue
		}
		var raw json.RawMessage
		if err := json.NewDecoder(strings.NewReader(trimmed[i:])).Decode(&raw); err == nil && matchesJSONType(raw, wantType) {
			return raw, true
		}
	}
	return nil, false
}

func schemaRootType(schema []byte) string {
	var parsed struct {
		Type string `json:"type"`
	}
	if json.Unmarshal(schema, &parsed) == nil {
		return parsed.Type
	}
	return ""
}

func matchJSONValue(s, wantType string) (json.RawMessage, bool) {
	raw := bytes.TrimSpace([]byte(s))
	if !matchesJSONType(raw, wantType) {
		return nil, false
	}
	return json.RawMessage(raw), true
}

func matchesJSONType(raw []byte, wantType string) bool {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 || !json.Valid(trimmed) {
		return false
	}
	switch wantType {
	case "object":
		return trimmed[0] == '{'
	case "array":
		return trimmed[0] == '['
	default:
		return true
	}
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
