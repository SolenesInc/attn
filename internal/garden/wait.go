package garden

import (
	"strings"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

type Wait struct {
	Note       string          `json:"note"`
	Deadline   time.Time       `json:"deadline"`
	Conditions []WaitCondition `json:"conditions"`
	SetAt      time.Time       `json:"set_at"`
	SetBy      who.Actor       `json:"set_by,omitzero"`
}

type WaitConditionKind = protocol.SeedWaitConditionKind

const (
	WaitSeedCloses  = protocol.SeedWaitConditionKindSeedCloses
	WaitPullRequest = protocol.SeedWaitConditionKindPullRequest
)

const WaitWakeKey = "wait-deadline"

type WaitCondition struct {
	Kind   WaitConditionKind `json:"kind"`
	Target string            `json:"target"`
}

type WaitEndCause = protocol.SeedWaitEndCause

const (
	WaitEndDeadline   = protocol.SeedWaitEndCauseDeadline
	WaitEndCondition  = protocol.SeedWaitEndCauseCondition
	WaitEndMessage    = protocol.SeedWaitEndCauseMessage
	WaitEndAnswer     = protocol.SeedWaitEndCauseAnswer
	WaitEndNews       = protocol.SeedWaitEndCauseNews
	WaitEndCanceled   = protocol.SeedWaitEndCauseCanceled
	WaitEndSeedClosed = protocol.SeedWaitEndCauseSeedClosed
	WaitEndNewTender  = protocol.SeedWaitEndCauseNewTender
	WaitEndWakeNow    = protocol.SeedWaitEndCauseWakeNow
)

type WaitEnd struct {
	At     time.Time    `json:"at"`
	Cause  WaitEndCause `json:"cause"`
	Detail string       `json:"detail,omitempty"`
	Woke   who.Party    `json:"woke,omitzero"`
}

const MaxWaitNoteBytes = 8 << 10

type WaitRequest struct {
	Note         string
	At           string
	In           string
	SeedCloses   []string
	PullRequests []string
}

func ParseWait(seedID string, r WaitRequest, setBy who.Actor, now time.Time) (Wait, error) {
	note := strings.TrimSpace(r.Note)
	if note == "" {
		return Wait{}, protocol.Refuse(protocol.RefusalInvalidInput, "a wait needs a note saying what to do when it ends: {attn seed wait %s -m \"<what to do next>\" --in 2h}", seedID)
	}
	if n := len(note); n > MaxWaitNoteBytes {
		return Wait{}, protocol.Refuse(protocol.RefusalLimit, "that wait note is %d bytes and the limit is %d; put the detail on the seed with {attn seed note} and point the note at it", n, MaxWaitNoteBytes)
	}
	deadline, err := waitDeadline(seedID, r.At, r.In, now)
	if err != nil {
		return Wait{}, err
	}
	conditions := []WaitCondition{}
	for _, raw := range r.SeedCloses {
		target := strings.TrimSpace(raw)
		if err := ValidateID(target); err != nil {
			return Wait{}, err
		}
		if target == seedID {
			return Wait{}, protocol.Refuse(protocol.RefusalInvalidInput, "%s cannot wait for itself to close; a seed's own harvest ends its wait", seedID)
		}
		conditions = append(conditions, WaitCondition{Kind: WaitSeedCloses, Target: target})
	}
	for _, prID := range r.PullRequests {
		conditions = append(conditions, WaitCondition{Kind: WaitPullRequest, Target: prID})
	}
	return Wait{Note: note, Deadline: deadline, Conditions: conditions, SetAt: now.UTC(), SetBy: setBy}, nil
}

func waitDeadline(seedID, at, in string, now time.Time) (time.Time, error) {
	at, in = strings.TrimSpace(at), strings.TrimSpace(in)
	var when time.Time
	switch {
	case at != "" && in != "":
		return time.Time{}, protocol.Refuse(protocol.RefusalInvalidInput, "pass {in} or {at}, not both")
	case in != "":
		d, err := protocol.ParseDuration(in)
		if err != nil || d <= 0 {
			return time.Time{}, protocol.Refuse(protocol.RefusalInvalidInput, "{in} takes a positive duration such as 20m, 2h30m or 7d, got %q", in)
		}
		when = now.Add(d)
	case at != "":
		parsed, err := time.Parse(time.RFC3339, at)
		if err != nil {
			return time.Time{}, protocol.Refuse(protocol.RefusalInvalidInput, "{at} takes an RFC3339 time such as 2026-11-04T14:20:00Z, got %q", at)
		}
		if !parsed.After(now) {
			return time.Time{}, protocol.Refuse(protocol.RefusalInvalidInput, "{at} %s has already passed", at)
		}
		when = parsed
	default:
		return time.Time{}, protocol.Refuse(protocol.RefusalInvalidInput, "a wait needs a deadline, the time it ends if nothing ends it first: {attn seed wait %s --in 2h -m \"…\"}, or pass {at} with an RFC3339 time", seedID)
	}
	return when.UTC().Truncate(time.Second), nil
}

func (w Wait) SeedsAwaited() []string { return w.targets(WaitSeedCloses) }

func (w Wait) PullRequestsAwaited() []string { return w.targets(WaitPullRequest) }

func (w Wait) targets(kind WaitConditionKind) []string {
	var targets []string
	for _, c := range w.Conditions {
		if c.Kind == kind {
			targets = append(targets, c.Target)
		}
	}
	return targets
}
