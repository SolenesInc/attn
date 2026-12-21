package chat

import (
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
)

// Compaction is the notice of a chat's newest compaction: one per compaction, logged as it starts and set in place
// with how it ended.
type Compaction struct {
	id     string
	notice chatlog.Notice
}

const CompactCommand = "/compact"

func compactionPrefix(agent string) string { return "n/" + agent + "/c/" }

func IsCompactCommand(text string) bool { return strings.TrimSpace(text) == CompactCommand }

// CompactTrigger is what made a compaction that starts now: idle with no run open, request in a run of /compact, and
// full in any other run.
func CompactTrigger(runOpen, asked bool) chatlog.CompactTrigger {
	switch {
	case !runOpen:
		return chatlog.CompactIdle
	case asked:
		return chatlog.CompactRequest
	}
	return chatlog.CompactFull
}

// RecoverCompaction is the compaction e logged for agent, so a chat harness brought up from the log knows the newest.
func RecoverCompaction(agent string, e chatlog.Entry) (*Compaction, bool) {
	n, ok := e.Data.(chatlog.Notice)
	if !ok || n.Compaction == nil || !strings.HasPrefix(e.ID, compactionPrefix(agent)) {
		return nil, false
	}
	return &Compaction{id: e.ID, notice: n}, true
}

func (c *Compaction) Open() bool { return c != nil && c.notice.Compacting() }

func (c *Compaction) Event() chatlog.NoticeEvent { return c.notice.Event }

func (c *Compaction) Of() chatlog.Compaction { return *c.notice.Compaction }

func (c *Compaction) InputID() string {
	if c == nil {
		return ""
	}
	_, id, _ := strings.Cut(c.id, "/c/in/")
	return id
}

// StartCompaction logs a compaction notice for the journal line at end of agent.
func (s *Step) StartCompaction(agent string, end, at int64, event chatlog.NoticeEvent, of chatlog.Compaction) *Compaction {
	return s.StartCompactionFor(agent, strconv.FormatInt(end, 10), at, event, of)
}

// StartCompactionFor logs a compaction notice keyed by key under agent.
func (s *Step) StartCompactionFor(agent, key string, at int64, event chatlog.NoticeEvent, of chatlog.Compaction) *Compaction {
	c := &Compaction{id: compactionPrefix(agent) + key, notice: chatlog.Notice{Event: event, Compaction: &of, At: at}}
	s.Change(chatlog.Add{ID: c.id, Data: c.notice})
	return c
}

func (s *Step) SetCompaction(c *Compaction, event chatlog.NoticeEvent, of chatlog.Compaction) *Compaction {
	n := c.notice
	n.Event, n.Compaction = event, &of
	s.Change(chatlog.Set{ID: c.id, Data: n})
	return &Compaction{id: c.id, notice: n}
}

// EndCompaction sets an open compaction to event with message, and leaves one that ended as it is.
func (s *Step) EndCompaction(c *Compaction, event chatlog.NoticeEvent, message string) *Compaction {
	if !c.Open() {
		return c
	}
	of := c.Of()
	of.Message = message
	return s.SetCompaction(c, event, of)
}
