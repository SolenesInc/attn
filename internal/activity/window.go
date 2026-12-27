package activity

import (
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/transcript"
)

const (
	ClipThinking   = 600
	ClipAssistant  = 400
	ClipUser       = 300
	ClipToolCall   = 200
	ClipToolResult = 150
)

const (
	MaxEvents = 200
	MaxChars  = 32000
)

type Window struct {
	Events     []transcript.Event
	NextCursor string
	Report     Report
}

type Report struct {
	DroppedOld  int
	TotalEvents int
	HitEventCap bool
	HitCharCap  bool
}

func (r Report) Truncated() bool { return r.DroppedOld > 0 }

func (r Report) String() string {
	if !r.Truncated() {
		return ""
	}
	switch {
	case r.HitEventCap:
		return fmt.Sprintf("dropped %d of %d events (max_events=%d)", r.DroppedOld, r.TotalEvents, MaxEvents)
	case r.HitCharCap:
		return fmt.Sprintf("dropped %d of %d events (max_chars=%d)", r.DroppedOld, r.TotalEvents, MaxChars)
	default:
		return fmt.Sprintf("dropped %d of %d events", r.DroppedOld, r.TotalEvents)
	}
}

const MaxPages = 50

var ErrDeltaTooLarge = fmt.Errorf("activity: delta exceeds %d pages of %d events", MaxPages, MaxEvents)

func ReadPages(cursor string, readPage func(cursor string, limit int) (transcript.EventPage, error)) (Window, error) {
	window := Window{}
	at := cursor
	for page := 0; ; page++ {
		if page >= MaxPages {
			return Window{}, ErrDeltaTooLarge
		}
		read, err := readPage(at, MaxEvents+1)
		if err != nil {
			return Window{}, err
		}
		window.Report.TotalEvents += len(read.Events)
		window.NextCursor = read.NextCursor
		window.Events = tail(append(window.Events, read.Events...), MaxEvents+1)
		if read.AtEnd {
			break
		}
		at = read.NextCursor
	}
	window.cap()
	return window, nil
}

func tail(events []transcript.Event, n int) []transcript.Event {
	if len(events) <= n {
		return events
	}
	return append(events[:0], events[len(events)-n:]...)
}

func (w *Window) cap() {
	if w.Report.TotalEvents > MaxEvents {
		w.Report.DroppedOld += w.Report.TotalEvents - MaxEvents
		w.Report.HitEventCap = true
	}
	if len(w.Events) > MaxEvents {
		w.Events = w.Events[len(w.Events)-MaxEvents:]
	}
	total := 0
	keepFrom := len(w.Events)
	for i := len(w.Events) - 1; i >= 0; i-- {
		size := len(clip(w.Events[i])) + 24
		if total+size > MaxChars {
			break
		}
		total += size
		keepFrom = i
	}
	if keepFrom > 0 {
		w.Report.DroppedOld += keepFrom
		w.Report.HitCharCap = true
		w.Events = w.Events[keepFrom:]
	}
}

func clipFor(kind string) int {
	switch kind {
	case transcript.EventKindThinking:
		return ClipThinking
	case transcript.EventKindAssistant:
		return ClipAssistant
	case transcript.EventKindUser, transcript.EventKindAttn:
		return ClipUser
	case transcript.EventKindToolCall:
		return ClipToolCall
	default:
		return ClipToolResult
	}
}

func clip(event transcript.Event) string {
	text := strings.Join(strings.Fields(event.Text), " ")
	budget := clipFor(event.Kind)
	if len(text) <= budget {
		return text
	}
	return prompts.CutAtRune(text, budget) + "…"
}
