// Package transcripts ports the Agent SDK's functions that read transcripts without Claude Code. Its contract is
// docs/internal/sdk-contract/transcripts.md, and internal/sdkparity/corpus/transcripts holds the reference's answers.
package transcripts

import (
	"bufio"
	"bytes"
	"cmp"
	"encoding/json"
	"errors"
	"io"
	"maps"
	"slices"

	"github.com/victorarias/attn/internal/claudesdk"
)

type ForkCopyOptions struct {
	// SessionID is the fork's. The copy then ends with the state lines the fork needs under its own id.
	SessionID string `json:"sessionId,omitzero"`
	// Before is the uuid of the first message to leave out.
	Before string `json:"before,omitzero"`
	// EndAtCut leaves the copy at the cut: enough to show, not to resume.
	EndAtCut     bool `json:"endAtCut,omitzero"`
	WithoutNames bool `json:"withoutNames,omitzero"`
	// Plan renames the source's plan to the caller's copy of it.
	Plan ForkPlan `json:"plan,omitzero"`
}

type ForkPlan struct {
	From string `json:"from"`
	To   string `json:"to"`
}

type ForkCopyResult struct {
	WasCut bool `json:"wasCut"`
	// LeftWorktree is text from the transcript: show it, never open it.
	LeftWorktree claudesdk.Opt[string] `json:"leftWorktree,omitzero"`
}

// CopyTranscriptForFork copies a session's transcript into the transcript of a fork and closes destination, on an error
// too. The caller opens both files, and messages keep their uuids.
func CopyTranscriptForFork(source io.Reader, destination io.WriteCloser, o ForkCopyOptions) (ForkCopyResult, error) {
	out := bufio.NewWriter(destination)
	c := forkCopy{o: o, out: out, links: map[string]link{}, states: map[string]stateLine{}}
	err := errors.Join(c.copy(source), out.Flush(), destination.Close())
	if err != nil {
		return ForkCopyResult{}, err
	}
	return c.result, nil
}

// link is a line of the conversation's chain. A turn is a user or assistant message. A place in the chain is a turn's
// uuid, null for the start of a conversation, or absent when the chain does not say.
type link struct {
	turn   bool
	parent claudesdk.Null[string]
}

// elsewhere is the place of a conversation that was moved to a line with no turn above it.
var elsewhere = claudesdk.Some("")

type forkCopy struct {
	o      ForkCopyOptions
	out    *bufio.Writer
	result ForkCopyResult

	sessions []string // each as its JSON text
	unnamed  bool
	states   map[string]stateLine // by what they hold
	seen     int
	rewindTo claudesdk.Null[string]

	links map[string]link
	leaf  claudesdk.Null[string]
	owner json.RawMessage
}

func (c *forkCopy) copy(source io.Reader) error {
	lines := bufio.NewReader(source)
	for {
		line, err := lines.ReadBytes('\n')
		if err != nil && err != io.EOF {
			return err
		}
		if line = bytes.TrimSuffix(line, []byte("\n")); len(line) > 0 || err == nil {
			if c.line(line); c.result.WasCut && c.o.EndAtCut {
				break
			}
		}
		if err == io.EOF {
			break
		}
	}
	c.rewind()
	if !c.o.EndAtCut {
		c.finish()
	}
	return nil
}

func (c *forkCopy) write(line string) {
	c.out.WriteString(line)
	c.out.WriteByte('\n')
}

func (c *forkCopy) line(raw []byte) {
	text := claudesdk.DecodeUTF8(raw)
	e := readEntry(text)
	if !c.result.WasCut && c.o.Before != "" && bytes.Contains(text, []byte(`"uuid":"`+c.o.Before+`"`)) {
		c.result.WasCut = true
		if c.rewindTo = e.parent(); c.rewindTo.IsNull() && !(e.root() && c.knows(e)) {
			c.rewindTo = claudesdk.Null[string]{}
		}
	}
	if !c.result.WasCut {
		if lines, changed := c.rewrite(e); changed {
			for _, line := range lines {
				c.write(line)
			}
			return
		}
		c.write(c.renamePlan(raw))
		c.follow(e)
	}
	if state, ok := e.state(); ok {
		c.seen++
		state.seen, state.afterCut = c.seen, c.result.WasCut
		c.states[state.holds()] = state
	}
}

// follow keeps what the end of the copy needs to know of a line above the cut: whose session it is, and where the
// conversation stands.
func (c *forkCopy) follow(e entry) {
	session, named := e.fields.last("sessionId")
	_, chained := e.fields.last("parentUuid")
	chained = chained || !e.object && bytes.HasPrefix(bytes.TrimLeft(e.text, "\x00"), []byte(`{"parentUuid":`))
	if e.root() {
		c.sessions, c.unnamed, c.links, c.leaf = nil, false, map[string]link{}, claudesdk.Null[string]{}
		maps.DeleteFunc(c.states, func(_ string, s stateLine) bool { return s.session() != string(session) })
	}
	if uuid, _ := e.str("uuid"); chained && uuid != "" {
		l := link{turn: e.kind == "user" || e.kind == "assistant", parent: e.parent()}
		if l.parent.IsNull() && !e.root() {
			l.parent = claudesdk.Null[string]{}
		}
		c.links[uuid] = l
		if l.turn || l.parent.IsNull() {
			c.leaf = c.turnAt(uuid)
		}
	}
	if chained {
		c.owner = session
	}
	if e.kind == "last-prompt" && e.is("explicit") {
		leaf, _ := e.str("leafUuid")
		if _, known := c.links[leaf]; known || e.is("rewound") {
			if c.leaf = c.turnAt(leaf); leaf == "" {
				c.leaf = claudesdk.Nil[string]()
			} else if c.leaf.IsZero() {
				c.leaf = elsewhere
			}
		}
	}
	if _, state := e.state(); !chained && !state || c.knows(e) {
		return
	}
	if !named {
		c.unnamed = true
		return
	}
	c.sessions = append(c.sessions, claudesdk.JSONStringify(session))
}

// knows reports whether an earlier line of this conversation names the session that e names, or none as e does.
func (c *forkCopy) knows(e entry) bool {
	session, named := e.fields.last("sessionId")
	if !named {
		return c.unnamed
	}
	return slices.Contains(c.sessions, claudesdk.JSONStringify(session))
}

// turnAt is the turn a line hangs from: the line itself, or the nearest one above it.
func (c *forkCopy) turnAt(uuid string) claudesdk.Null[string] {
	for range c.links {
		l, ok := c.links[uuid]
		if !ok {
			break
		}
		if l.turn {
			return claudesdk.Some(uuid)
		}
		if l.parent.IsNull() {
			return l.parent
		}
		uuid, _ = l.parent.Get()
	}
	return claudesdk.Null[string]{}
}

type rewound struct {
	Type      string                 `json:"type"`
	LeafUUID  claudesdk.Null[string] `json:"leafUuid"`
	Explicit  bool                   `json:"explicit"`
	Rewound   bool                   `json:"rewound"`
	SessionID json.RawMessage        `json:"sessionId,omitempty"`
}

// rewind points the fork at the message the cut one answered, when the last message kept is on another branch.
func (c *forkCopy) rewind() {
	at := c.rewindTo
	if to, ok := c.rewindTo.Get(); ok {
		at = c.turnAt(to)
	}
	if at.IsZero() || c.leaf.IsZero() || at == c.leaf {
		return
	}
	line := rewound{Type: "last-prompt", LeafUUID: at, Explicit: true, Rewound: true, SessionID: c.owner}
	if !at.IsNull() {
		line.LeafUUID = c.rewindTo
	}
	data, err := json.Marshal(line)
	if err != nil {
		panic(err)
	}
	c.write(claudesdk.JSONStringify(data))
}

// finish writes the state lines a resumed session reads. With one session in the source its own are in place already,
// but for those from after the cut.
func (c *forkCopy) finish() {
	states := slices.SortedFunc(maps.Values(c.states), func(a, b stateLine) int { return cmp.Compare(a.seen, b.seen) })
	for _, session := range c.sessions {
		c.stateLines(states, session, len(c.sessions) == 1)
	}
	if fork := quote(c.o.SessionID); c.o.SessionID != "" && !slices.Contains(c.sessions, fork) {
		c.stateLines(states, fork, false)
	}
}

func (c *forkCopy) stateLines(states []stateLine, session string, onlyAfterCut bool) {
	for _, s := range states {
		if s.afterCut || !onlyAfterCut {
			c.write(s.of(session))
		}
	}
}
