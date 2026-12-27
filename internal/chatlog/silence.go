package chatlog

import (
	"strings"
)

// Speech is what a run has said so far to the person.
type Speech struct {
	begun     bool
	continued bool
	byAttn    bool
	held      bool
	hidden    bool
	wrote     bool
	words     bool
}

func (s *Speech) Hear(d Data) {
	if n, ok := d.(Notice); ok && n.Event == NoticeContinued && !s.begun {
		s.continued, s.byAttn = true, n.ByAttn
	}
	if n, ok := d.(Notice); ok && n.Event == NoticeHidden {
		s.hidden = true
	}
	if !InRun(d) {
		return
	}
	if !s.begun {
		handed, attns := d.(Attn)
		s.begun, s.held, s.byAttn = true, handed.Held, attns && (s.byAttn || !s.continued)
	}
	switch d := d.(type) {
	case User:
		s.wrote = true
	case Assistant:
		s.words = s.words || strings.TrimSpace(d.Text) != ""
	}
}

// ByAttn holds for a run that attn's input started, and for one that continues such a run.
func (s Speech) ByAttn() bool { return s.begun && s.byAttn }

func (s Speech) silent() bool { return s.ByAttn() && !s.wrote && (s.hidden || !s.words) }
