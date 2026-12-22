package fakeagent

import (
	"bytes"
	"encoding/json"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

// PlayClaude is the player: each process it starts plays that process of rec back by the positional rule. It writes
// the recorded stdout lines up to the next recorded stdin line, then reads one stdin line, and stops with exit 1 when
// that line's kind differs from the recorded one. The idle frame that follows a result counts as recorded before any
// stdin event the tap caught between them. In process it first lets the caller's synctest bubble settle by
// sleeping settleStep, so a stdin line already waiting before a run of output lines, written before the caller read
// what the reference read first, stops it too, and writes each later line of the run at its recorded gap after the line
// before it, on the bubble's clock, so the caller handles each line as far as the reference had before the next.
// At a recorded stdin end it waits for stdin to end; at a recorded signal it waits for that signal and then exits or
// ignores it as the CLI did. A control_response carries the request id the caller used in its matching request. For
// a timing scenario it writes each line, and exits, at its recorded offset.
func PlayClaude(sc sdkparity.Scenario, rec sdkparity.Recording) *ClaudeCLI {
	timed := sc.Has(sdkparity.TagTiming)
	return &ClaudeCLI{program: func(proc int) cliProgram {
		var events []sdkparity.WireEvent
		for _, e := range rec.Wire {
			if e.Proc == proc {
				events = append(events, e)
			}
		}
		events = idleBeforeStdin(events)
		return func(p *cliProcess) cliEnd {
			pl := &player{p: p, events: events, timed: timed, ids: map[string]string{}}
			if len(events) == 0 {
				return pl.diverge("process %d was started, but the recording has %d processes", proc, len(rec.Spawns))
			}
			return pl.play()
		}
	}}
}

type player struct {
	p       *cliProcess
	events  []sdkparity.WireEvent
	timed   bool
	ids     map[string]string
	signals []syscall.Signal
	in      int
}

func (pl *player) play() cliEnd {
	for i := 0; i < len(pl.events); i++ {
		e := pl.events[i]
		switch e.Dir {
		case sdkparity.DirOut:
			if pl.p.early() {
				return pl.diverge("a stdin line arrived before out #%d, which the reference read first", e.Seq)
			}
			for run := i; i < len(pl.events) && pl.events[i].Dir == sdkparity.DirOut; i++ {
				switch {
				case pl.timed:
					if !pl.p.sleepUntil(pl.events[i].T) {
						return cliEnd{killed: true}
					}
				case pl.p.bubble && i > run:
					if !pl.p.sleep(gap(pl.events[i-1], pl.events[i])) {
						return cliEnd{killed: true}
					}
				}
				if err := pl.p.write(pl.mapped(pl.events[i])); err != nil {
					return cliEnd{code: 1}
				}
			}
			i--
		case sdkparity.DirIn:
			if end, done := pl.read(e); done {
				return end
			}
		case sdkparity.DirStdinEnd:
			if end, done := pl.awaitStdinEnd(); done {
				return end
			}
		case sdkparity.DirSignal:
			sig, ok := pl.awaitSignal()
			if !ok {
				return cliEnd{killed: true}
			}
			if name := sdkparity.SignalName(sig); name != e.Signal {
				return pl.diverge("got %s where the recording has %s", name, e.Signal)
			}
			if i+1 < len(pl.events) && pl.events[i+1].Dir == sdkparity.DirExit && pl.events[i+1].Signal == e.Signal {
				return cliEnd{signal: sig}
			}
		case sdkparity.DirStderr:
			if err := pl.p.writeStderr(*e.Raw); err != nil {
				return cliEnd{code: 1}
			}
		case sdkparity.DirExit:
			if pl.timed && !pl.p.sleepUntil(e.T) {
				return cliEnd{killed: true}
			}
			if e.Signal != "" {
				return cliEnd{signal: signalNamed(e.Signal)}
			}
			code := 0
			if e.Code != nil {
				code = *e.Code
			}
			return cliEnd{code: code}
		case sdkparity.DirDeath:
			for {
				if _, ok := pl.p.next(); !ok {
					return cliEnd{killed: true}
				}
			}
		}
	}
	return pl.diverge("the recording ends without an exit")
}

// idleBeforeStdin moves each idle frame the CLI wrote right after a result ahead of the stdin events the tap caught
// between the two. The CLI writes that idle without reading stdin, and the SDK writes its next line or ends stdin once
// it has read the result, so where the tap catches that stdin event is a race: in 37 of 80 reference runs of
// attn-chat/compaction on SDK 0.3.353 (2026-12-20) the /compact prompt came between the result and the idle. A caller that
// sends only once the CLI is idle, as attn's chat does, would otherwise wait on a player that waits on it.
func idleBeforeStdin(events []sdkparity.WireEvent) []sdkparity.WireEvent {
	for i, e := range events {
		if !isIdleFrame(e) {
			continue
		}
		first := i
		for first > 0 && (events[first-1].Dir == sdkparity.DirIn || events[first-1].Dir == sdkparity.DirStdinEnd) {
			first--
		}
		if first == i || first == 0 || !isResult(events[first-1]) {
			continue
		}
		copy(events[first+1:i+1], events[first:i])
		events[first] = e
	}
	return events
}

func isResult(e sdkparity.WireEvent) bool {
	return e.Dir == sdkparity.DirOut && strings.HasPrefix(sdkparity.FrameKind(e.Line), "result/")
}

func isIdleFrame(e sdkparity.WireEvent) bool {
	if e.Dir != sdkparity.DirOut || sdkparity.FrameKind(e.Line) != "system/session_state_changed" {
		return false
	}
	var frame struct {
		State string `json:"state"`
	}
	return json.Unmarshal(e.Line, &frame) == nil && frame.State == "idle"
}

// gap is how long after the line before it the CLI wrote a line.
func gap(before, line sdkparity.WireEvent) time.Duration {
	return time.Duration((line.T - before.T) * float64(time.Millisecond))
}

func (pl *player) read(want sdkparity.WireEvent) (cliEnd, bool) {
	pl.in++
	for {
		ev, ok := pl.p.next()
		switch {
		case !ok:
			return cliEnd{killed: true}, true
		case ev.signal != 0:
			pl.signals = append(pl.signals, ev.signal)
		case ev.eof:
			return pl.diverge("stdin ended where in #%d (%s) was recorded", pl.in, sdkparity.FrameKind(want.Line)), true
		default:
			if got, kind := sdkparity.FrameKind(ev.line), sdkparity.FrameKind(want.Line); got != kind {
				return pl.diverge("diverged at in #%d: got %s, the recording has %s", pl.in, got, kind), true
			}
			if recorded, used := requestID(want.Line), requestID(ev.line); recorded != "" {
				pl.ids[recorded] = used
			}
			if recorded, used := userUUID(want.Line), userUUID(ev.line); recorded != "" {
				pl.ids[recorded] = used
			}
			return cliEnd{}, false
		}
	}
}

func (pl *player) awaitStdinEnd() (cliEnd, bool) {
	for {
		ev, ok := pl.p.next()
		switch {
		case !ok:
			return cliEnd{killed: true}, true
		case ev.signal != 0:
			pl.signals = append(pl.signals, ev.signal)
		case ev.eof:
			return cliEnd{}, false
		default:
			return pl.diverge("a stdin line arrived where the recording has stdin end"), true
		}
	}
}

func (pl *player) awaitSignal() (syscall.Signal, bool) {
	if len(pl.signals) > 0 {
		sig := pl.signals[0]
		pl.signals = pl.signals[1:]
		return sig, true
	}
	for {
		ev, ok := pl.p.next()
		if !ok {
			return 0, false
		}
		if ev.signal != 0 {
			return ev.signal, true
		}
	}
}

func (pl *player) diverge(format string, args ...any) cliEnd {
	pl.p.say(format, args...)
	return cliEnd{code: 1}
}

// mapped is a recorded stdout line with the request id of a control_response, or the user message's uuid of a
// command_lifecycle, swapped for the one the caller used.
func (pl *player) mapped(e sdkparity.WireEvent) sdkparity.WireEvent {
	if e.Line == nil {
		return e
	}
	kind := sdkparity.FrameKind(e.Line)
	if kind != "control_response/success" && kind != "control_response/error" && kind != "command_lifecycle" {
		return e
	}
	var frame map[string]any
	dec := json.NewDecoder(bytes.NewReader(e.Line))
	dec.UseNumber()
	if dec.Decode(&frame) != nil {
		return e
	}
	holder, field := frame, "command_uuid"
	if kind != "command_lifecycle" {
		holder, _ = frame["response"].(map[string]any)
		field = "request_id"
	}
	recorded, _ := holder[field].(string)
	used, ok := pl.ids[recorded]
	if !ok {
		return e
	}
	holder[field] = used
	e.Line = encodeLine(frame)
	return e
}

func userUUID(line json.RawMessage) string {
	var frame struct {
		Type string `json:"type"`
		UUID string `json:"uuid"`
	}
	if json.Unmarshal(line, &frame) != nil || frame.Type != "user" {
		return ""
	}
	return frame.UUID
}

func requestID(line json.RawMessage) string {
	var frame struct {
		Type      string `json:"type"`
		RequestID string `json:"request_id"`
	}
	if json.Unmarshal(line, &frame) != nil || frame.Type != "control_request" {
		return ""
	}
	return frame.RequestID
}

func encodeLine(v any) json.RawMessage {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	_ = enc.Encode(v)
	return bytes.TrimSuffix(buf.Bytes(), []byte("\n"))
}

func signalNamed(name string) syscall.Signal {
	for _, sig := range []syscall.Signal{syscall.SIGTERM, syscall.SIGINT, syscall.SIGHUP, syscall.SIGKILL} {
		if sdkparity.SignalName(sig) == name {
			return sig
		}
	}
	return syscall.SIGTERM
}
