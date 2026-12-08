package pty

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/ghosttyvt"
)

type TextBlock struct {
	ID       uint64  `json:"id"`
	Command  *string `json:"command,omitempty"`
	ExitCode *int32  `json:"exit_code,omitempty"`
	Output   string  `json:"output"`
}

type ReadTextInfo struct {
	Text            string     `json:"text"`
	Block           *TextBlock `json:"block,omitempty"`
	PromptExpected  bool       `json:"prompt_expected"`
	IntegrationSeen bool       `json:"integration_seen"`
	AtPrompt        bool       `json:"at_prompt"`
	LastBlockID     uint64     `json:"last_block_id"`
	PromptBlockID   uint64     `json:"prompt_block_id"`
	LastLineID      uint64     `json:"last_line_id"`
	Prompts         uint64     `json:"prompts"`
}

type WaitBlockParams struct {
	AfterBlockID      *uint64 `json:"after_block_id,omitempty"`
	PastPromptBlockID *uint64 `json:"past_prompt_block_id,omitempty"`
	Until             string  `json:"until"`
	FirstPrompt       bool    `json:"first_prompt,omitempty"`
	AfterLineID       uint64  `json:"after_line_id,omitempty"`
	PastPrompts       uint64  `json:"past_prompts,omitempty"`
	TailLines         int     `json:"tail_lines,omitempty"`
}

type WaitBlockResult struct {
	Block    *TextBlock `json:"block,omitempty"`
	Line     *TextLine  `json:"line,omitempty"`
	Refused  bool       `json:"refused,omitempty"`
	Exited   bool       `json:"exited,omitempty"`
	ExitCode *int       `json:"exit_code,omitempty"`
}

// TextLine is a typed line that ended: its status is the status of its last statement.
type TextLine struct {
	ID         uint64  `json:"id"`
	ExitCode   *int32  `json:"exit_code,omitempty"`
	DurationMs uint64  `json:"duration_ms"`
	Output     *string `json:"output,omitempty"`
}

var ErrNoShellIntegration = errors.New("OSC 133 rule: this shell has no command marks; run --wait and wait --until prompt cannot work here; use send or run without --wait")

func (bt *blockTable) readState() ReadTextInfo {
	return ReadTextInfo{IntegrationSeen: bt.integrationSeen, AtPrompt: bt.atPrompt, LastBlockID: bt.lastCompletedID, PromptBlockID: bt.promptBlockID(), LastLineID: bt.lines.lastID, Prompts: bt.lines.prompts}
}

func (bt *blockTable) lineOutcome(term *ghosttyvt.Terminal, params WaitBlockParams) (WaitBlockResult, bool) {
	if ended := bt.lines.ended; ended != nil && ended.id > params.AfterLineID {
		line := &TextLine{ID: ended.id, ExitCode: ended.exitCode, DurationMs: uint64(ended.duration.Milliseconds())}
		sx, sy, startOK := ended.outputRef.point()
		ex, ey, endOK := ended.endRef.point()
		if params.TailLines > 0 && startOK && endOK {
			if output, err := term.TextRange(sx, sy, ex, ey, ended.endInclusive); err == nil {
				parts := strings.Split(strings.TrimRight(output, "\n"), "\n")
				tail := strings.Join(parts[max(0, len(parts)-params.TailLines):], "\n")
				line.Output = &tail
			}
		}
		return WaitBlockResult{Line: line}, true
	}
	if bt.lines.open == nil && bt.lines.lastID == params.AfterLineID && bt.lines.prompts > params.PastPrompts {
		return WaitBlockResult{Refused: true}, true
	}
	return WaitBlockResult{}, false
}

func (bt *blockTable) promptBlockID() uint64 {
	if bt.pending != nil {
		return bt.pending.id
	}
	return bt.nextID
}

func (bt *blockTable) readBlock(term *ghosttyvt.Terminal, after *uint64) (*TextBlock, error) {
	var found *trackedBlock
	if after == nil {
		if len(bt.completed) > 0 {
			found = bt.completed[len(bt.completed)-1]
		}
	} else {
		for _, b := range bt.completed {
			if b.id > *after {
				found = b
				break
			}
		}
	}
	if found == nil {
		return nil, errors.New("no completed command block is available (OSC 133 command-start marks are required to read output)")
	}
	sx, sy, startOK := found.outputRef.point()
	ex, ey, endOK := found.endRef.point()
	if !startOK || !endOK {
		return nil, fmt.Errorf("command block %d output is no longer in scrollback", found.id)
	}
	output, err := term.TextRange(sx, sy, ex, ey, found.endInclusive)
	if err != nil {
		return nil, fmt.Errorf("command block %d: %w", found.id, err)
	}
	return &TextBlock{ID: found.id, Command: found.command, ExitCode: found.exitCode, Output: output}, nil
}

func (s *Session) textChangedLocked() {
	if s.textChanged != nil {
		close(s.textChanged)
		s.textChanged = nil
	}
}

func (s *Session) readText(mode string, lines int) (ReadTextInfo, error) {
	s.replayMu.Lock()
	defer s.replayMu.Unlock()
	if s.wireFeed == nil || s.ghostty == nil {
		return ReadTextInfo{}, errors.New("terminal text is unavailable")
	}
	table := s.wireFeed.blocks.table
	info := table.readState()
	info.PromptExpected = s.promptExpected
	if !info.IntegrationSeen {
		if group, ok := s.foregroundProcessGroup(); ok {
			info.AtPrompt = group == s.childProcessGroup()
		}
	}
	switch mode {
	case "screen":
		info.Text = s.ghostty.ViewportText()
	case "scrollback":
		info.Text = s.ghostty.PlainText()
		if lines > 0 {
			parts := strings.Split(strings.TrimRight(info.Text, "\n"), "\n")
			if len(parts) > lines {
				info.Text = strings.Join(parts[len(parts)-lines:], "\n")
			}
		}
	case "last":
		block, err := table.readBlock(s.ghostty, nil)
		if err != nil {
			return info, err
		}
		info.Block, info.Text = block, block.Output
	default:
		return info, fmt.Errorf("unknown terminal read mode %q", mode)
	}
	return info, nil
}

func (s *Session) waitBlock(ctx context.Context, params WaitBlockParams) (WaitBlockResult, error) {
	if params.Until != "prompt" && params.Until != "exit" && params.Until != "bracketed_paste" && params.Until != "line" {
		return WaitBlockResult{}, fmt.Errorf("unknown wait condition %q", params.Until)
	}
	for {
		s.replayMu.Lock()
		if s.wireFeed == nil || s.ghostty == nil {
			s.replayMu.Unlock()
			info := s.sessionInfo()
			if !info.Running {
				return WaitBlockResult{Exited: true, ExitCode: info.ExitCode}, nil
			}
			return WaitBlockResult{}, errors.New("terminal closed before wait completed")
		}
		table := s.wireFeed.blocks.table
		state := table.readState()
		if params.Until == "prompt" {
			if !state.IntegrationSeen && (!params.FirstPrompt || !s.promptExpected) {
				s.replayMu.Unlock()
				return WaitBlockResult{}, ErrNoShellIntegration
			}
			switch {
			case params.AfterBlockID != nil:
				if state.LastBlockID > *params.AfterBlockID {
					block, err := table.readBlock(s.ghostty, params.AfterBlockID)
					s.replayMu.Unlock()
					return WaitBlockResult{Block: block}, err
				}
			case state.AtPrompt && (params.PastPromptBlockID == nil || state.PromptBlockID != *params.PastPromptBlockID):
				s.replayMu.Unlock()
				return WaitBlockResult{}, nil
			}
		}
		if params.Until == "line" {
			if outcome, ok := table.lineOutcome(s.ghostty, params); ok {
				s.replayMu.Unlock()
				return outcome, nil
			}
		}
		if params.Until == "bracketed_paste" && s.ghostty.BracketedPaste() {
			s.replayMu.Unlock()
			return WaitBlockResult{}, nil
		}
		select {
		case <-s.exited:
			s.replayMu.Unlock()
			info := s.sessionInfo()
			return WaitBlockResult{Exited: true, ExitCode: info.ExitCode}, nil
		default:
		}
		if s.textChanged == nil {
			s.textChanged = make(chan struct{})
		}
		changed := s.textChanged
		s.replayMu.Unlock()
		select {
		case <-ctx.Done():
			return WaitBlockResult{}, ctx.Err()
		case <-s.exited:
			continue
		case <-changed:
		}
	}
}

func (m *Manager) ReadText(id, mode string, lines int) (ReadTextInfo, error) {
	session, err := m.getSession(id)
	if err != nil {
		return ReadTextInfo{}, err
	}
	return session.readText(mode, lines)
}

func (m *Manager) WaitBlock(ctx context.Context, id string, params WaitBlockParams) (WaitBlockResult, error) {
	session, err := m.getSession(id)
	if err != nil {
		return WaitBlockResult{}, err
	}
	return session.waitBlock(ctx, params)
}
