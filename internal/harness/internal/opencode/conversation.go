package opencode

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"slices"
	"time"

	"github.com/victorarias/attn/internal/harness"
)

const (
	// interruptLimit is a tripwire: a 2.5.1 server ended an interrupted turn within 50 ms in the probe.
	interruptLimit = 10 * time.Second
	idlePoll       = 50 * time.Millisecond
	// recentMessages is how far back a delivery looks for its own message before it interrupts a turn again.
	recentMessages = 50
)

// conversation is a session's root conversation in its profile's server, which takes attn's input itself.
type conversation struct {
	r       *runtime
	profile string
	session harness.SessionID
	id      string
}

type pendingCompaction struct {
	profile string
	session harness.SessionID
	input   string
}

func (a adapter) Conversation(facts harness.SessionFacts) harness.Conversation {
	if facts.Lifetime != harness.InServer || facts.Conversation == "" || facts.Profile == "" {
		return harness.TypedConversation(errors.New("this OpenCode session has no conversation in its profile's OpenCode server to compact"))
	}
	return conversation{r: a.r, profile: facts.Profile, session: facts.Session, id: facts.Conversation}
}

func (conversation) CanCompact() error { return nil }

// messageID is the server's id for input id, the same on every attempt, so a retry the server already took is not
// placed twice.
func messageID(input string) string {
	if input == "" {
		input = rand.Text()
	}
	sum := sha256.Sum256([]byte(input))
	return "msg_attn" + hex.EncodeToString(sum[:12])
}

func (c conversation) Deliver(ctx context.Context, in harness.Input) harness.Custody {
	if in.PendingApproval {
		return harness.Custody{Outcome: harness.NotMine}
	}
	ctx, cancel := context.WithTimeout(ctx, serverStartLimit)
	defer cancel()
	at, release, err := c.r.reachHeld(ctx, c.profile)
	if err != nil {
		return harness.Custody{Reason: fmt.Sprintf("reach profile %s's OpenCode server: %v", profileLabel(c.profile), err)}
	}
	defer release()
	id := messageID(in.ID)
	took, err := c.place(ctx, at, id, in)
	if err != nil {
		return harness.Custody{Reason: fmt.Sprintf("deliver to OpenCode conversation %s: %v", c.id, err)}
	}
	return harness.Custody{Outcome: harness.Taken, At: time.Now(), TookAs: took}
}

func (c conversation) place(ctx context.Context, at endpoint, id string, in harness.Input) (harness.TurnUse, error) {
	call, cancel := context.WithTimeout(ctx, serverCallLimit)
	running, err := at.active(call)
	cancel()
	if err != nil {
		return 0, err
	}
	took, delivery := harness.Queue, "queue"
	if running[c.id] {
		switch in.Turn {
		case harness.Steer:
			took, delivery = harness.Steer, "steer"
		case harness.Interrupt:
			placed, err := c.placed(ctx, at, id)
			if err != nil {
				return 0, err
			}
			if placed {
				return harness.Interrupt, nil
			}
			if err := c.interrupt(ctx, at); err != nil {
				return 0, err
			}
			took = harness.Interrupt
		}
	}
	m := message{ID: id, Text: in.Text, Resume: true, Delivery: delivery}
	call, cancel = context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	if in.Voice == harness.VoiceAttn {
		return took, at.synthetic(call, c.id, m)
	}
	return took, at.prompt(call, c.id, m)
}

// placed reports whether the server already holds message id, waiting or delivered.
func (c conversation) placed(ctx context.Context, at endpoint, id string) (bool, error) {
	ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	waiting, err := at.inbox(ctx, c.id)
	if err != nil {
		return false, err
	}
	if slices.ContainsFunc(waiting, func(i inboxItem) bool { return i.ID == id }) {
		return true, nil
	}
	recent, err := at.messages(ctx, c.id, "desc", "", "", recentMessages)
	if err != nil {
		return false, err
	}
	return slices.ContainsFunc(recent.Data, func(m serverMessage) bool { return m.ID == id }), nil
}

// interrupt stops the running turn and waits until the server has ended it.
func (c conversation) interrupt(ctx context.Context, at endpoint) error {
	call, cancel := context.WithTimeout(ctx, serverCallLimit)
	_, err := at.interrupt(call, c.id)
	cancel()
	if err != nil {
		return err
	}
	ctx, cancel = context.WithTimeout(ctx, interruptLimit)
	defer cancel()
	for {
		running, err := at.active(ctx)
		if err != nil {
			return err
		}
		if !running[c.id] {
			return nil
		}
		select {
		case <-ctx.Done():
			return fmt.Errorf("the interrupted turn did not end within %s", interruptLimit)
		case <-time.After(idlePoll):
		}
	}
}

func (c conversation) Compact(ctx context.Context, in harness.Input) harness.Custody {
	ctx, cancel := context.WithTimeout(ctx, serverStartLimit)
	defer cancel()
	at, release, err := c.r.reachHeld(ctx, c.profile)
	if err != nil {
		return harness.Custody{Reason: fmt.Sprintf("reach profile %s's OpenCode server: %v", profileLabel(c.profile), err)}
	}
	defer release()
	call, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	running, err := at.active(call)
	if err != nil {
		return harness.Custody{Reason: fmt.Sprintf("read whether OpenCode conversation %s runs a turn: %v", c.id, err)}
	}
	if running[c.id] {
		if holder := c.r.host.Sessions().Holder(c.profile, c.id); holder != "" {
			c.r.host.Events().Compaction(holder, harness.Compaction{Input: in.ID, Result: harness.CompactionBusy, Reason: "the conversation runs a turn"})
			return harness.Custody{Outcome: harness.Taken, At: time.Now()}
		}
		return harness.Custody{Outcome: harness.Deferred, Reason: "the conversation runs a turn"}
	}
	c.r.compacting(c.id, pendingCompaction{profile: c.profile, session: c.session, input: in.ID})
	if err := at.compact(call, c.id, messageID(in.ID)); err != nil {
		c.r.compactedIf(c.id, in.ID)
		return harness.Custody{Reason: fmt.Sprintf("compact OpenCode conversation %s: %v", c.id, err)}
	}
	return harness.Custody{Outcome: harness.Taken, At: time.Now()}
}

// compacting remembers the pending compact attn asked of conversation, which its end answers.
func (r *runtime) compacting(conversation string, p pendingCompaction) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.compacts[conversation] = p
}

func (r *runtime) compacted(conversation string) (pendingCompaction, bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	p, asked := r.compacts[conversation]
	delete(r.compacts, conversation)
	return p, asked
}

func (r *runtime) compactedIf(conversation, input string) (pendingCompaction, bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	p, asked := r.compacts[conversation]
	if !asked || p.input != input {
		return pendingCompaction{}, false
	}
	delete(r.compacts, conversation)
	return p, true
}

func (r *runtime) profileCompacts(profile string) map[string]pendingCompaction {
	r.mu.Lock()
	defer r.mu.Unlock()
	var out map[string]pendingCompaction
	for conv, p := range r.compacts {
		if p.profile == profile {
			if out == nil {
				out = map[string]pendingCompaction{}
			}
			out[conv] = p
		}
	}
	return out
}

func (r *runtime) takeProfileCompacts(profile string) map[string]pendingCompaction {
	r.mu.Lock()
	defer r.mu.Unlock()
	var out map[string]pendingCompaction
	for conv, p := range r.compacts {
		if p.profile == profile {
			if out == nil {
				out = map[string]pendingCompaction{}
			}
			out[conv] = p
			delete(r.compacts, conv)
		}
	}
	return out
}
