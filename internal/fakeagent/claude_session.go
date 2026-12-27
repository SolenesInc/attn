package fakeagent

import (
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"

	"github.com/google/uuid"
)

// claudeSession is what a stand-in claude chat remembers, on disk as Claude Code keeps a session: each message under its
// uuid, oldest first. A fork copies the messages with their uuids under an id of its own, and a resume at a message holds
// nothing after it, as 2.1.353 did (sdkparity corpus sessions/fork, sessions/resume-at-message). A resume of a session it
// never kept starts empty, where Claude Code refuses (sessions/gone).
type claudeSession struct {
	path     string
	mu       sync.Mutex
	messages []claudeMessage
}

type claudeMessage struct {
	UUID string `json:"uuid"`
	Said string `json:"said"`
}

// noClaudeMessage is a resume at a message that the session does not hold.
type noClaudeMessage string

func (at noClaudeMessage) Error() string { return "no message " + string(at) }

func openClaudeSession(cfg config, id, from, at string) (*claudeSession, error) {
	path := func(id string) string { return filepath.Join(cfg.Bin, "claude-session-"+id+".jsonl") }
	s := &claudeSession{path: path(id)}
	if from == "" {
		return s, nil
	}
	data, err := os.ReadFile(path(from))
	if errors.Is(err, fs.ErrNotExist) {
		return s, nil
	}
	if err != nil {
		return nil, err
	}
	for line := range strings.Lines(string(data)) {
		var message claudeMessage
		if err := json.Unmarshal([]byte(line), &message); err != nil {
			return nil, err
		}
		s.messages = append(s.messages, message)
	}
	if at != "" {
		last := slices.IndexFunc(s.messages, func(m claudeMessage) bool { return m.UUID == at })
		if last < 0 {
			return nil, noClaudeMessage(at)
		}
		s.messages = s.messages[:last+1]
	}
	if id == from {
		return s, nil
	}
	copied := s.messages
	s.messages = nil
	for _, message := range copied {
		if err := s.hear(message.UUID, message.Said); err != nil {
			return nil, err
		}
	}
	return s, nil
}

func (s *claudeSession) hear(id, said string) error {
	if id == "" {
		id = uuid.NewString()
	}
	message := claudeMessage{UUID: id, Said: said}
	line, err := json.Marshal(message)
	if err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	file, err := os.OpenFile(s.path, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		return err
	}
	defer file.Close()
	if _, err := file.Write(append(line, '\n')); err != nil {
		return err
	}
	s.messages = append(s.messages, message)
	return nil
}

func (s *claudeSession) remembers() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	said := make([]string, len(s.messages))
	for i, message := range s.messages {
		said[i] = message.Said
	}
	return said
}
