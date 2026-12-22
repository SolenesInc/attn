package fakeagent

import (
	"bytes"
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"syscall"

	"github.com/victorarias/attn/internal/sdkparity"
)

// ScriptClaude is the scripted CLI: each process it starts runs the scenario's cli script, for the failures and
// frames the real CLI rarely shows. expect reads one stdin line and stops with exit 1 when its kind differs, a kind
// without a subtype matching every subtype; emit_raw writes a line as given and logs it as the tap would; answer
// writes a control_response to the last control request read, with that request's id; an emitted
// command_lifecycle names the last user message read that had a uuid; ask writes a CLI-to-SDK control request, whose
// answer a later expect of a control_response reads; cancel cancels the last ask. ignore_eof keeps the CLI running after stdin ends, and ignore_sigterm records SIGTERM and carries on. An expect of stdin_end
// waits for stdin to end, and sleep waits, on the bubble's clock in process. After the last step it reads stdin to
// its end and exits 0. An exit step exits as the step before it writes, so the process log holds no stdin end or
// signal that reaches the process after that write, though it still holds any stdin line. As the executable it records its own process log, and its exit observer records its
// death.
func ScriptClaude(sc sdkparity.Scenario) *ClaudeCLI {
	return &ClaudeCLI{program: func(int) cliProgram {
		return func(p *cliProcess) cliEnd {
			s := &scripted{p: p}
			if sc.CLI == nil {
				return s.diverge("%s has no cli script", sc.Name)
			}
			return s.run(sc.CLI.Steps)
		}
	}}
}

type scripted struct {
	p             *cliProcess
	ignoreEOF     bool
	ignoreSigterm bool
	lastRequest   string
	lastUser      string
	asks          []string
	asked         int
	lastAsk       string
	stdinEnded    bool
}

func (s *scripted) run(steps []sdkparity.CLIStep) cliEnd {
	for i, step := range steps {
		var err error
		if i+1 < len(steps) && steps[i+1].Exit != nil {
			s.p.lastWrite()
		}
		switch {
		case step.Expect == sdkparity.ExpectStdinEnd:
			line, end, done := s.read()
			switch {
			case done:
				return end
			case line != nil:
				return s.diverge("step %d expects stdin to end, got %s", i+1, sdkparity.FrameKind(line))
			}
			s.stdinEnded = true
		case step.Sleep > 0:
			if !s.p.sleep(step.Sleep) {
				return cliEnd{killed: true}
			}
		case step.Expect != "":
			line, end, done := s.read()
			switch {
			case done:
				return end
			case line == nil:
				return s.diverge("stdin ended where step %d expects %s", i+1, step.Expect)
			}
			if got := sdkparity.FrameKind(line); got != step.Expect && !strings.HasPrefix(got, step.Expect+"/") {
				return s.diverge("step %d expects %s, got %s", i+1, step.Expect, got)
			}
			if id := requestID(line); id != "" {
				s.lastRequest = id
			}
			if id := userUUID(line); id != "" {
				s.lastUser = id
			}
			if id, ok := responseID(line); ok {
				if !slices.Contains(s.asks, id) {
					return s.diverge("step %d: the control_response answers %q, which no open ask has", i+1, id)
				}
				s.asks = slices.DeleteFunc(s.asks, func(a string) bool { return a == id })
			}
		case step.Answer != nil:
			err = s.emit(withID(step.Answer, "response", "request_id", s.lastRequest), false)
		case step.Emit != nil:
			frame := step.Emit
			if sdkparity.FrameKind(frame) == "command_lifecycle" && s.lastUser != "" {
				frame = withID(frame, "", "command_uuid", s.lastUser)
			}
			err = s.emit(frame, step.Unterminated)
		case step.EmitRaw != nil:
			line := sdkparity.LineEvent(sdkparity.DirOut, []byte(*step.EmitRaw))
			line.Unterminated = step.Unterminated
			err = s.p.write(line)
		case step.Ask != nil:
			s.asked++
			id := requestID(step.Ask)
			ask := step.Ask
			if id == "" {
				id = fmt.Sprintf("scripted-ask-%d", s.asked)
				ask = withID(ask, "", "request_id", id)
			}
			s.asks = append(s.asks, id)
			s.lastAsk = id
			err = s.emit(ask, false)
		case step.Cancel:
			err = s.emit(encodeLine(map[string]any{"type": "control_cancel_request", "request_id": s.lastAsk}), false)
		case step.IgnoreEOF:
			s.ignoreEOF = true
		case step.IgnoreSigterm:
			s.ignoreSigterm = true
		case step.Stderr != nil:
			err = s.p.writeStderr(*step.Stderr)
		case step.Exit != nil:
			return cliEnd{code: *step.Exit}
		}
		if err != nil {
			return cliEnd{code: 1}
		}
	}
	if s.stdinEnded && !s.ignoreEOF {
		return cliEnd{code: 0}
	}
	for {
		line, end, done := s.read()
		if done {
			return end
		}
		if line == nil && !s.ignoreEOF {
			return cliEnd{code: 0}
		}
	}
}

// read is the next stdin line, nil at stdin end; done when a signal or a kill ends the CLI first.
func (s *scripted) read() (line []byte, end cliEnd, done bool) {
	for {
		ev, ok := s.p.next()
		switch {
		case !ok:
			return nil, cliEnd{killed: true}, true
		case ev.signal == syscall.SIGTERM && s.ignoreSigterm:
		case ev.signal != 0:
			return nil, cliEnd{signal: ev.signal}, true
		case ev.eof:
			return nil, cliEnd{}, false
		default:
			return ev.line, cliEnd{}, false
		}
	}
}

func (s *scripted) emit(frame json.RawMessage, unterminated bool) error {
	var compact bytes.Buffer
	if err := json.Compact(&compact, frame); err != nil {
		return err
	}
	return s.p.write(sdkparity.WireEvent{Line: compact.Bytes(), Unterminated: unterminated})
}

func (s *scripted) diverge(format string, args ...any) cliEnd {
	s.p.say(format, args...)
	return cliEnd{code: 1}
}

// withID sets field at the top of frame, or inside its field under, to id.
func withID(frame json.RawMessage, under, field, id string) json.RawMessage {
	var v map[string]any
	dec := json.NewDecoder(bytes.NewReader(frame))
	dec.UseNumber()
	if dec.Decode(&v) != nil {
		return frame
	}
	target := v
	if under != "" {
		inner, _ := v[under].(map[string]any)
		if inner == nil {
			return frame
		}
		target = inner
	}
	target[field] = id
	return encodeLine(v)
}

func responseID(line json.RawMessage) (string, bool) {
	var frame struct {
		Type     string `json:"type"`
		Response struct {
			RequestID string `json:"request_id"`
		} `json:"response"`
	}
	if json.Unmarshal(line, &frame) != nil || frame.Type != "control_response" {
		return "", false
	}
	return frame.Response.RequestID, true
}
