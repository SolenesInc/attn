package fakeagent

import (
	"encoding/json"
	"errors"
	"io"
	"os"
)

type codexHistoryBase struct {
	ThreadID      string `json:"thread_id"`
	EndByteOffset int64  `json:"end_byte_offset"`
}

type codexRolloutLine struct {
	Type    string `json:"type"`
	Payload struct {
		codexHistoryItem
		HistoryBase        *codexHistoryBase  `json:"history_base"`
		ReplacementHistory []codexHistoryItem `json:"replacement_history"`
	} `json:"payload"`
}

type codexHistoryItem struct {
	Role    string `json:"role"`
	Content []struct {
		Text string `json:"text"`
	} `json:"content"`
}

// DeveloperTexts returns the developer messages Codex would send the model with the conversation's next prompt. A
// compaction leaves only the instructions the conversation was last loaded with, as codex 0.172.0 and 0.179.0 recorded.
func (s *CodexServer) DeveloperTexts(conversation string) []string {
	s.t.Helper()
	var texts []string
	s.call(methodDeveloperTexts, serverThreadParams{ThreadID: conversation}, &texts)
	return texts
}

func codexForkedAt(parent *codexServerThread) (*codexHistoryBase, error) {
	info, err := os.Stat(parent.c.transcript)
	if errors.Is(err, os.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	return &codexHistoryBase{ThreadID: parent.c.conversation, EndByteOffset: info.Size()}, nil
}

func codexDeveloperMessage(text string) map[string]any {
	return map[string]any{"type": "message", "role": "developer", "content": []map[string]any{{"type": "input_text", "text": text}}}
}

func codexResponseItem(item any) map[string]any {
	return map[string]any{"timestamp": now(), "type": "response_item", "payload": item}
}

func codexCompacted(instructions string) map[string]any {
	history := []any{}
	if instructions != "" {
		history = append(history, codexDeveloperMessage(instructions))
	}
	return map[string]any{"timestamp": now(), "type": "compacted", "payload": map[string]any{"message": "", "replacement_history": history}}
}

func (s *codexAppServer) developerTexts(path string, end int64) ([]string, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	var source io.Reader = file
	if end > 0 {
		source = io.LimitReader(file, end)
	}
	texts := []string{}
	add := func(items ...codexHistoryItem) {
		for _, item := range items {
			for _, content := range item.Content {
				if item.Role == "developer" {
					texts = append(texts, content.Text)
				}
			}
		}
	}
	lines := json.NewDecoder(source)
	for {
		var line codexRolloutLine
		if err := lines.Decode(&line); errors.Is(err, io.EOF) {
			return texts, nil
		} else if err != nil {
			return nil, err
		}
		switch line.Type {
		case "session_meta":
			if base := line.Payload.HistoryBase; base != nil {
				parent, _ := s.findRollout(base.ThreadID)
				if texts, err = s.developerTexts(parent, base.EndByteOffset); err != nil {
					return nil, err
				}
			}
		case "compacted":
			texts = texts[:0]
			add(line.Payload.ReplacementHistory...)
		case "response_item":
			add(line.Payload.codexHistoryItem)
		}
	}
}
