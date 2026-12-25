package codex

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/codexshared"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/transcript"
)

func serveCodexTools(config map[string]any, offered harness.AgentTools, ok bool) (launchMap string) {
	if !ok {
		return ""
	}
	served, launchMap := offered.MapAtLaunch()
	for _, s := range CodexAgentToolServer(served.URL, CodexSetting{Key: "http_headers.Authorization", Value: "Bearer " + served.Credential}) {
		config[s.Key] = s.Value
	}
	return launchMap
}

func (r *codexShared) instruct(ctx context.Context, params map[string]any, launchAs protocol.SessionID, hasTools bool, launchMap, profile, dir string) error {
	instructions, _ := r.host.Sessions().Instructions(launchAs, hasTools, launchMap, "")
	if instructions == "" {
		return nil
	}
	prior, sent := params["developerInstructions"].(string)
	if !sent {
		user, err := r.userConfig(ctx, profile, dir)
		if err != nil {
			return fmt.Errorf("read your Codex developer_instructions to keep them beside attn's: %w", err)
		}
		prior = user.DeveloperInstructions
	}
	params["developerInstructions"] = strings.TrimSpace(prior + "\n\n" + instructions)
	return nil
}

func (r *codexShared) restoreMap(ctx context.Context, client *codexshared.Client, profile, conversation string) {
	offered, _ := r.host.ServerTools(sharedCodexServerPrefix + profile)
	_, launchMap := offered.MapAtLaunch()
	if client == nil || launchMap == "" || conversation == "" {
		return
	}
	if err := r.addMissingMap(ctx, client, conversation, launchMap); err != nil {
		r.host.Logf("shared Codex: checking conversation %s for attn's intent map: %v", conversation, err)
	}
}

func (r *codexShared) addMissingMap(ctx context.Context, client *codexshared.Client, conversation, launchMap string) error {
	ctx, cancel := context.WithTimeout(ctx, codexServerCallLimit)
	defer cancel()
	raw, err := client.Call(ctx, "thread/read", map[string]any{"threadId": conversation})
	if err != nil {
		return err
	}
	var read struct {
		Thread struct {
			Path   string `json:"path"`
			Status struct {
				Type string `json:"type"`
			} `json:"status"`
		} `json:"thread"`
	}
	if err := json.Unmarshal(raw, &read); err != nil || read.Thread.Path == "" || read.Thread.Status.Type == codexTurnRunning {
		return err
	}
	rollouts := mapRollouts{rows: mapRows(launchMap), codexHome: codexHome(harness.UserEnv(r.host))}
	if holds, err := rollouts.hold(r.transcriptPath(read.Thread.Path), wholeRollout); err != nil || holds {
		return err
	}
	return injectDeveloperText(ctx, client, conversation, launchMap)
}

func injectDeveloperText(ctx context.Context, client *codexshared.Client, conversation, text string) error {
	_, err := client.Call(ctx, "thread/inject_items", map[string]any{
		"threadId": conversation,
		"items": []any{map[string]any{
			"type": "message", "role": "developer",
			"content": []any{map[string]any{"type": "input_text", "text": text}},
		}},
	})
	return err
}

func mapRows(launchMap string) []string {
	return slices.DeleteFunc(strings.Split(launchMap, "\n"), func(line string) bool { return !strings.HasPrefix(line, "- ") })
}

const (
	wholeRollout     = -1
	codexTurnRunning = "active"
)

type mapRollouts struct {
	rows      []string
	codexHome string
}

type codexHistoryItem struct {
	Type    string `json:"type"`
	Role    string `json:"role"`
	Content []struct {
		Text string `json:"text"`
	} `json:"content"`
}

func (m mapRollouts) in(items ...codexHistoryItem) bool {
	for _, item := range items {
		if item.Type != "message" || item.Role != "developer" {
			continue
		}
		for _, content := range item.Content {
			if slices.ContainsFunc(m.rows, func(row string) bool { return strings.Contains(content.Text, row) }) {
				return true
			}
		}
	}
	return false
}

func (m mapRollouts) hold(path string, end int64) (bool, error) {
	file, err := os.Open(path)
	if err != nil {
		return false, err
	}
	defer file.Close()
	var source io.Reader = file
	if end != wholeRollout {
		source = io.LimitReader(file, end)
	}
	holds := false
	lines := bufio.NewReaderSize(source, 1<<20)
	for {
		line, err := lines.ReadBytes('\n')
		if errors.Is(err, io.EOF) {
			return holds, nil
		}
		if err != nil {
			return false, err
		}
		if holds, err = m.after(line, holds); err != nil {
			return false, err
		}
	}
}

func (m mapRollouts) after(line []byte, held bool) (bool, error) {
	if !slices.ContainsFunc([]string{"session_meta", "compacted", "developer"}, func(kind string) bool { return bytes.Contains(line, []byte(`"`+kind+`"`)) }) {
		return held, nil
	}
	var record struct {
		Type    string          `json:"type"`
		Payload json.RawMessage `json:"payload"`
	}
	if err := json.Unmarshal(line, &record); err != nil {
		return false, err
	}
	switch record.Type {
	case "session_meta":
		var meta struct {
			Base *struct {
				Conversation string `json:"thread_id"`
				End          int64  `json:"end_byte_offset"`
			} `json:"history_base"`
		}
		if err := json.Unmarshal(record.Payload, &meta); err != nil || meta.Base == nil {
			return held, err
		}
		base := transcript.FindCodexTranscriptForResume(m.codexHome, meta.Base.Conversation)
		if base == "" {
			return false, fmt.Errorf("the conversation %s it was forked from has no rollout", meta.Base.Conversation)
		}
		return m.hold(base, meta.Base.End)
	case "compacted":
		var compacted struct {
			History []codexHistoryItem `json:"replacement_history"`
		}
		err := json.Unmarshal(record.Payload, &compacted)
		return m.in(compacted.History...), err
	case "response_item":
		var item codexHistoryItem
		err := json.Unmarshal(record.Payload, &item)
		return held || m.in(item), err
	}
	return held, nil
}
