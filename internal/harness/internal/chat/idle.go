package chat

import (
	"context"
	"strconv"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/setting"
)

// idleCompactMinTokens is the least context size for idle compaction and compaction before a stale message.
// Receipt: T3 COMPACTION_SUGGESTION_MIN_TOKENS (packages/shared/src/claudeCompaction.ts), matching Claude Code's
// idleCompaction default of 200,000 tokens.
const idleCompactMinTokens int64 = 200_000

// idleCompactLead is how long before cache expiry attn compacts an idle chat.
// Receipt: T3 LEAD_MS (IdleCompaction.ts); attn's agent restart takes about 0.49 s (idleAfter receipt), so 2 minutes
// is a tripwire margin that resumes and compacts while the cache is still warm.
const idleCompactLead = 2 * time.Minute

type idleFacts struct {
	End       chatlog.End
	Compacted bool
	Idle      bool
	Model     string
}

func idleCompaction(f idleFacts, mode string, now time.Time) (at time.Time, ok bool) {
	if mode != setting.ChatIdleCompactionBeforeCacheExpires {
		return time.Time{}, false
	}
	if !f.Idle || f.Compacted || f.End.Outcome != chatlog.Answered {
		return time.Time{}, false
	}
	if f.End.Context == nil || f.End.Context.Used < idleCompactMinTokens {
		return time.Time{}, false
	}
	if f.Model != "" && f.End.Model != "" && f.Model != f.End.Model {
		return time.Time{}, false
	}
	if f.End.CacheExpiresAt <= 0 {
		return time.Time{}, false
	}
	expires := time.UnixMilli(f.End.CacheExpiresAt)
	if !expires.After(now) {
		return time.Time{}, false
	}
	at = expires.Add(-idleCompactLead)
	if at.Before(now) {
		at = now
	}
	return at, true
}

func returnCompaction(f idleFacts, mode string, now time.Time) bool {
	if mode != setting.ChatIdleCompactionBeforeCacheExpires && mode != setting.ChatIdleCompactionOnReturn {
		return false
	}
	if !f.Idle || f.Compacted || f.End.Outcome != chatlog.Answered {
		return false
	}
	if f.End.Context == nil || f.End.Context.Used < idleCompactMinTokens {
		return false
	}
	if f.End.CacheExpiresAt <= 0 {
		return false
	}
	expires := time.UnixMilli(f.End.CacheExpiresAt)
	return !expires.After(now)
}

type idleRead struct {
	facts  idleFacts
	endSeq int64
}

func (c *Chat) idleMode() string {
	if !setting.ParseBool(c.h.host.Setting(setting.ChatIdleCompactionEnabled)) {
		return ""
	}
	return c.h.host.Setting(setting.ChatIdleCompaction)
}

func (c *Chat) readIdleFacts(ctx context.Context) (idleRead, error) {
	c.mu.Lock()
	closing := c.closing
	hasAgent := c.agent != nil
	mapperIdle := c.idle
	c.mu.Unlock()
	if closing {
		return idleRead{}, nil
	}
	head, err := c.log.Head(ctx)
	if err != nil {
		return idleRead{}, err
	}
	if head.TakenFrom(c.h.def.ID()) || c.leavesFor(head) != nil || (head.Harness != "" && head.Harness != c.h.def.ID()) {
		return idleRead{}, nil
	}
	stored, err := c.log.Stored(ctx)
	if err != nil {
		return idleRead{}, err
	}
	held, err := c.log.Held(ctx)
	if err != nil {
		return idleRead{}, err
	}
	end, endSeq, open, compacted, err := lastIdleEnd(ctx, c.log)
	if err != nil {
		return idleRead{}, err
	}
	if end.Harness != "" && end.Harness != string(c.h.def.ID()) {
		return idleRead{}, nil
	}
	model, err := ModelOf(ctx, c.log)
	if err != nil {
		return idleRead{}, err
	}
	currentModel := ""
	harnessChanged := false
	mapper := c.h.mapper(c)
	if end.Model != "" {
		end.Model = mapper.ResolveModel(head.AgentConfig, end.Model)
	}
	if model != nil {
		if model.Harness != "" && model.Harness != c.h.def.ID() {
			harnessChanged = true
		} else if model.ID != "" {
			currentModel = mapper.ResolveModel(head.AgentConfig, model.ID)
		}
	}
	idle := !open && len(stored) == 0 && len(held) == 0 && (!hasAgent || mapperIdle) && !harnessChanged
	return idleRead{
		facts: idleFacts{
			End:       end,
			Compacted: compacted,
			Idle:      idle,
			Model:     currentModel,
		},
		endSeq: endSeq,
	}, nil
}

func lastIdleEnd(ctx context.Context, log *chatlog.Chat) (end chatlog.End, endSeq int64, open, compacted bool, err error) {
	before := int64(0)
	foundEnd := false
	hasUser := false
	sawCompaction := false
	for {
		page, err := log.Page(ctx, before, PageSize)
		if err != nil {
			return chatlog.End{}, 0, false, false, err
		}
		for i := len(page.Entries) - 1; i >= 0; i-- {
			e := page.Entries[i]
			if !foundEnd {
				switch d := e.Data.(type) {
				case chatlog.End:
					end, endSeq, foundEnd = d, e.Seq, true
				case chatlog.Notice:
					if d.Compaction != nil {
						compacted = true
					}
				default:
					return chatlog.End{}, 0, true, compacted, nil
				}
				continue
			}
			switch d := e.Data.(type) {
			case chatlog.End:
				return end, endSeq, false, compacted || (sawCompaction && !hasUser), nil
			case chatlog.User:
				hasUser = true
				return end, endSeq, false, compacted, nil
			case chatlog.Notice:
				if d.Compaction != nil {
					sawCompaction = true
				}
			}
		}
		if len(page.Entries) < PageSize {
			return end, endSeq, open, compacted || (foundEnd && sawCompaction && !hasUser), nil
		}
		before = page.Entries[0].Seq
	}
}

func (c *Chat) syncCompactTimer(ctx context.Context) {
	if ctx.Err() != nil {
		return
	}
	mode := c.idleMode()
	if mode != setting.ChatIdleCompactionBeforeCacheExpires {
		c.disarmCompactTimer()
		return
	}
	read, err := c.readIdleFacts(ctx)
	if err != nil {
		return
	}
	now := c.h.host.Clock().Now()
	at, ok := idleCompaction(read.facts, mode, now)
	if !ok {
		c.disarmCompactTimer()
		return
	}
	c.armCompactTimer(read.endSeq, at, now)
}

func (c *Chat) armCompactTimer(endSeq int64, at, now time.Time) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.closing {
		return
	}
	if c.compactTimer != nil && c.compactEnd == endSeq && c.compactAt.Equal(at) {
		return
	}
	c.stopCompactTimerLocked()
	c.compactGen++
	gen := c.compactGen
	delay := max(at.Sub(now), 0)
	timer := c.h.host.Clock().AfterFunc(harness.ChatCompactTimer, delay, func() {
		c.onCompactTimer(gen)
	})
	c.compactTimer, c.compactEnd, c.compactAt = timer, endSeq, at
}

func (c *Chat) disarmCompactTimer() {
	c.mu.Lock()
	c.stopCompactTimerLocked()
	c.mu.Unlock()
}

func (c *Chat) stopCompactTimerLocked() {
	c.compactGen++
	if c.compactTimer != nil {
		c.compactTimer.Stop()
		c.compactTimer, c.compactEnd, c.compactAt = nil, 0, time.Time{}
	}
}

func (c *Chat) onCompactTimer(gen uint64) {
	c.mu.Lock()
	if c.compactGen != gen || c.closing {
		c.mu.Unlock()
		return
	}
	c.compactTimer, c.compactEnd, c.compactAt = nil, 0, time.Time{}
	c.mu.Unlock()

	ctx := c.h.host.Life().Context()
	if ctx.Err() != nil {
		return
	}
	mode := c.idleMode()
	read, err := c.readIdleFacts(ctx)
	if err != nil {
		return
	}
	if _, ok := idleCompaction(read.facts, mode, c.h.host.Clock().Now()); !ok {
		return
	}
	taken := chatlog.Take{Input: chatlog.Input{
		ID:      "idle/" + strconv.FormatInt(read.endSeq, 10),
		Author:  author(harness.VoiceAttn),
		Turn:    harness.Queue,
		Compact: chatlog.CompactIdle,
	}}
	if _, err := c.log.Commit(ctx, chatlog.Batch{Inputs: []chatlog.InputChange{taken}}); err != nil {
		c.h.host.Logf("%s: chat %s: commit idle compaction: %v", c.h.def.ID(), c.id, err)
		return
	}
	stored, err := c.log.Stored(ctx)
	if err != nil || len(stored) == 0 {
		return
	}
	_ = c.serve(ctx)
}

func (c *Chat) shouldCompactBeforeSend(ctx context.Context) bool {
	mode := c.idleMode()
	if mode != setting.ChatIdleCompactionBeforeCacheExpires && mode != setting.ChatIdleCompactionOnReturn {
		return false
	}
	read, err := c.readIdleFacts(ctx)
	if err != nil {
		return false
	}
	return returnCompaction(read.facts, mode, c.h.host.Clock().Now())
}
