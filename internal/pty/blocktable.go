package pty

import "time"

const maxBlocks = 200

type sharedRef struct {
	ref blockRef
	rc  int
}

func newSharedRef(r blockRef) *sharedRef { return &sharedRef{ref: r} }

func (s *sharedRef) acquire() { s.rc++ }

func (s *sharedRef) release() {
	s.rc--
	if s.rc <= 0 {
		s.rc = 0
		if s.ref != nil {
			s.ref.Free()
			s.ref = nil
		}
	}
}

func (s *sharedRef) freeIfUnheld() {
	if s.rc == 0 && s.ref != nil {
		s.ref.Free()
		s.ref = nil
	}
}

func (s *sharedRef) point() (x, y int, ok bool) {
	if s == nil || s.ref == nil {
		return 0, 0, false
	}
	return s.ref.ScreenPoint()
}

type trackedBlock struct {
	id           uint64
	promptRef    *sharedRef
	inputRef     *sharedRef
	outputRef    *sharedRef
	endRef       *sharedRef
	endInclusive bool
	command      *string
	exitCode     *int32
	hasCommand   bool
	altScreen    bool
}

func (b *trackedBlock) release() {
	for _, r := range []*sharedRef{b.promptRef, b.inputRef, b.outputRef, b.endRef} {
		if r != nil {
			r.release()
		}
	}
}

type openLine struct {
	id        uint64
	depth     int
	startedAt time.Time
	outputRef *sharedRef
}

type endedLine struct {
	id           uint64
	exitCode     *int32
	duration     time.Duration
	outputRef    *sharedRef
	endRef       *sharedRef
	endInclusive bool
}

func (l *endedLine) release() {
	for _, r := range []*sharedRef{l.outputRef, l.endRef} {
		if r != nil {
			r.release()
		}
	}
}

// lines tracks the line typed at the shell's prompt, from the first C at the prompt to the D that closes it. Marks
// a program inside the line writes nest inside it and end nothing. A prompt at the shell with no C since the last
// line counts in prompts: after a typed Enter, that is a line the shell refused.
type lines struct {
	open    *openLine
	ended   *endedLine
	lastID  uint64
	prompts uint64
}

type blockTable struct {
	completed       []*trackedBlock
	pending         *trackedBlock
	nextID          uint64
	integrationSeen bool
	atPrompt        bool
	lastCompletedID uint64
	lines           lines
}

func newBlockTable() *blockTable {
	return &blockTable{nextID: 1}
}

func (bt *blockTable) ApplyMarker(m osc133Marker, ref blockRef, altScreen bool, pendingWrap bool) {
	bt.integrationSeen = true
	cur := newSharedRef(ref)
	bt.applyToLine(m, cur, pendingWrap)
	switch m.Kind {
	case osc133PromptStart, osc133InputStart, osc133CommandEnd:
		bt.atPrompt = true
	case osc133PreExec:
		bt.atPrompt = false
	}

	if bt.pending != nil && bt.pending.hasCommand &&
		(m.Kind == osc133PromptStart || m.Kind == osc133InputStart || m.Kind == osc133PreExec) {
		bt.complete(bt.pending, cur, nil, pendingWrap)
		bt.pending = nil
	}

	switch m.Kind {
	case osc133PromptStart:
		if bt.pending != nil {
			bt.pending.release()
		}
		bt.pending = &trackedBlock{id: bt.nextID, promptRef: cur, altScreen: altScreen}
		cur.acquire()
		bt.nextID++
	case osc133InputStart:
		if bt.pending == nil {
			bt.pending = bt.openPending(cur, altScreen)
		}
		if bt.pending.inputRef != nil {
			bt.pending.inputRef.release()
		}
		bt.pending.inputRef = cur
		cur.acquire()
	case osc133PreExec:
		if bt.pending == nil {
			bt.pending = bt.openPending(cur, altScreen)
		}
		bt.pending.outputRef = cur
		cur.acquire()
		bt.pending.command = m.Cmdline
		bt.pending.hasCommand = true
	case osc133CommandEnd:
		p := bt.pending
		bt.pending = nil
		switch {
		case p != nil && p.hasCommand:
			bt.complete(p, cur, m.ExitCode, pendingWrap)
		case p != nil:
			bt.lastCompletedID = p.id
			p.release()
		}
	}

	cur.freeIfUnheld()
}

func (bt *blockTable) applyToLine(m osc133Marker, cur *sharedRef, pendingWrap bool) {
	l := &bt.lines
	switch {
	case l.open != nil && m.Kind == osc133PreExec:
		l.open.depth++
	case l.open != nil && m.Kind == osc133CommandEnd && l.open.depth > 0:
		l.open.depth--
	case l.open != nil && m.Kind == osc133CommandEnd:
		if l.ended != nil {
			l.ended.release()
		}
		open := l.open
		l.open = nil
		cur.acquire()
		l.ended = &endedLine{id: open.id, exitCode: m.ExitCode, duration: time.Since(open.startedAt), outputRef: open.outputRef, endRef: cur, endInclusive: pendingWrap}
	case l.open == nil && m.Kind == osc133PromptStart:
		l.prompts++
	case l.open == nil && m.Kind == osc133PreExec:
		l.lastID++
		cur.acquire()
		l.open = &openLine{id: l.lastID, startedAt: time.Now(), outputRef: cur}
	}
}

func (bt *blockTable) openPending(promptRef *sharedRef, altScreen bool) *trackedBlock {
	b := &trackedBlock{id: bt.nextID, promptRef: promptRef, altScreen: altScreen}
	promptRef.acquire()
	bt.nextID++
	return b
}

func (bt *blockTable) complete(p *trackedBlock, endRef *sharedRef, exitCode *int32, inclusive bool) {
	p.endRef = endRef
	p.endInclusive = inclusive
	endRef.acquire()
	p.exitCode = exitCode
	bt.appendCompleted(p)
}

func (bt *blockTable) appendCompleted(b *trackedBlock) {
	bt.lastCompletedID = b.id
	bt.completed = append(bt.completed, b)
	if len(bt.completed) > maxBlocks {
		evicted := bt.completed[:len(bt.completed)-maxBlocks]
		bt.completed = append([]*trackedBlock(nil), bt.completed[len(bt.completed)-maxBlocks:]...)
		for _, e := range evicted {
			e.release()
		}
	}
}

func (bt *blockTable) SnapshotBlocks() []AttachBlockData {
	out := make([]AttachBlockData, 0, len(bt.completed)+1)
	for _, b := range bt.completed {
		if d, ok := b.resolve(false); ok {
			out = append(out, d)
		}
	}
	if bt.pending != nil {
		if d, ok := bt.pending.resolve(true); ok {
			out = append(out, d)
		}
	}
	return out
}

func (bt *blockTable) Close() {
	for _, b := range bt.completed {
		b.release()
	}
	bt.completed = nil
	if bt.pending != nil {
		bt.pending.release()
		bt.pending = nil
	}
	if bt.lines.open != nil && bt.lines.open.outputRef != nil {
		bt.lines.open.outputRef.release()
	}
	if bt.lines.ended != nil {
		bt.lines.ended.release()
	}
	bt.lines = lines{}
}

func (b *trackedBlock) resolve(pending bool) (AttachBlockData, bool) {
	if b.altScreen {
		return AttachBlockData{}, false
	}
	_, promptY, ok := b.promptRef.point()
	if !ok {
		return AttachBlockData{}, false
	}
	d := AttachBlockData{ID: b.id, Pending: pending, PromptRow: int32(promptY)}
	if x, y, ok := b.inputRef.point(); ok {
		row, col := int32(y), int32(x)
		d.InputRow = &row
		d.InputCol = &col
	}
	if x, y, ok := b.outputRef.point(); ok {
		row, col := int32(y), int32(x)
		d.OutputStartRow, d.OutputStartCol = &row, &col
	}
	if !pending {
		x, y, ok := b.endRef.point()
		if !ok {
			return AttachBlockData{}, false
		}
		row := int32(y)
		d.EndRow = &row
		col := int32(x)
		d.EndCol, d.EndInclusive = &col, b.endInclusive
	}
	if b.hasCommand {
		cmd := ""
		if b.command != nil {
			cmd = *b.command
		}
		d.Command = &cmd
	}
	d.ExitCode = b.exitCode
	return d, true
}
