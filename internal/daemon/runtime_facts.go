package daemon

import (
	"bytes"
	"encoding/json"
	"time"

	"github.com/victorarias/attn/internal/bus"
	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/store"
)

type sessionRuntimeTurnSnapshot struct {
	OpenedAt     time.Time              `json:"opened_at,omitzero"`
	SettledAt    time.Time              `json:"settled_at,omitzero"`
	SettledBy    sessionmonitor.Settler `json:"settled_by,omitempty"`
	SnoozedUntil time.Time              `json:"snoozed_until,omitzero"`
	AgentAt      time.Time              `json:"agent_at,omitzero"`
	RequestedAt  time.Time              `json:"requested_at,omitzero"`
	CaptureAt    time.Time              `json:"capture_at,omitzero"`
}

type sessionRuntimeAutoSettleSnapshot struct {
	FiresAt      time.Time `json:"fires_at,omitzero"`
	Held         bool      `json:"held,omitempty"`
	DismissArmed bool      `json:"dismiss_armed,omitempty"`
}

type sessionRuntimeBranchSnapshot struct {
	Branch     string `json:"branch,omitempty"`
	IsWorktree bool   `json:"is_worktree,omitempty"`
	MainRepo   string `json:"main_repo,omitempty"`
	Repository string `json:"repository,omitempty"`
	Origin     string `json:"origin,omitempty"`
}

type sessionRuntimeSnapshot struct {
	Epoch              string                            `json:"epoch,omitempty"`
	Revision           uint64                            `json:"revision,omitempty"`
	Live               bool                              `json:"live,omitempty"`
	State              protocol.SessionState             `json:"state,omitempty"`
	StateSince         time.Time                         `json:"state_since,omitzero"`
	StateUpdated       time.Time                         `json:"state_updated,omitzero"`
	StateSequence      uint64                            `json:"state_sequence,omitempty"`
	StateReason        string                            `json:"state_reason,omitempty"`
	Quiet              bool                              `json:"quiet,omitempty"`
	Silent             bool                              `json:"silent,omitempty"`
	AutoSettle         *sessionRuntimeAutoSettleSnapshot `json:"auto_settle,omitempty"`
	UserRun            bool                              `json:"user_run,omitempty"`
	LastUserRunAt      time.Time                         `json:"last_user_run_at,omitzero"`
	UserStop           bool                              `json:"user_stop,omitempty"`
	NotificationStop   bool                              `json:"notification_stop,omitempty"`
	Turn               sessionRuntimeTurnSnapshot        `json:"turn,omitzero"`
	HarnessTitle       string                            `json:"harness_title,omitempty"`
	Branch             *sessionRuntimeBranchSnapshot     `json:"branch,omitempty"`
	LastModelRequestAt time.Time                         `json:"last_model_request_at,omitzero"`
	DriverRunID        string                            `json:"driver_run_id,omitempty"`
	DriverPath         string                            `json:"driver_path,omitempty"`
}

type sessionRuntimeFactPayload struct {
	SettledBy sessionmonitor.Settler  `json:"settled_by,omitempty"`
	Snapshot  *sessionRuntimeSnapshot `json:"snapshot,omitempty"`
}

func runtimeSnapshotOf(view sessionmonitor.View) *sessionRuntimeSnapshot {
	state := view.State.V
	turn := view.Turn.V
	snap := &sessionRuntimeSnapshot{
		Epoch:              view.Epoch.V,
		Revision:           view.Revision.V,
		Live:               view.Live.V,
		State:              state.State,
		StateSince:         state.Since,
		StateUpdated:       state.Updated,
		StateSequence:      state.Sequence,
		StateReason:        state.Reason,
		Quiet:              state.Quiet,
		Silent:             state.Silent,
		UserRun:            view.UserRun.V,
		LastUserRunAt:      view.LastUserRunAt.V,
		UserStop:           view.UserStop.V,
		NotificationStop:   view.NotificationStop.V,
		Turn:               sessionRuntimeTurnSnapshot(turn),
		HarnessTitle:       view.HarnessTitle.V,
		LastModelRequestAt: view.LastModelRequestAt.V,
		DriverRunID:        view.RunRecord.V.ID,
		DriverPath:         view.RunRecord.V.Path,
	}
	auto := view.AutoSettle.V
	if auto.DismissArmed || auto.Held || !auto.FiresAt.IsZero() {
		snap.AutoSettle = &sessionRuntimeAutoSettleSnapshot{
			FiresAt:      auto.FiresAt,
			Held:         auto.Held,
			DismissArmed: auto.DismissArmed,
		}
	}
	branch := view.Branch.V
	if branch.Branch != "" || branch.IsWorktree || branch.MainRepo != "" || branch.Repository != "" || branch.Origin != "" {
		snap.Branch = &sessionRuntimeBranchSnapshot{
			Branch:     branch.Branch,
			IsWorktree: branch.IsWorktree,
			MainRepo:   branch.MainRepo,
			Repository: branch.Repository,
			Origin:     branch.Origin,
		}
	}
	return snap
}

func (s *sessionRuntimeSnapshot) toView() sessionmonitor.View {
	if s == nil {
		return sessionmonitor.View{}
	}
	view := sessionmonitor.View{
		Epoch:    sessionmonitor.Value[string]{V: s.Epoch},
		Revision: sessionmonitor.Value[uint64]{V: s.Revision},
		Live:     sessionmonitor.Value[bool]{V: s.Live},
		State: sessionmonitor.Value[sessionmonitor.StateView]{V: sessionmonitor.StateView{
			State:    s.State,
			Since:    s.StateSince,
			Updated:  s.StateUpdated,
			Sequence: s.StateSequence,
			Reason:   s.StateReason,
			Quiet:    s.Quiet,
			Silent:   s.Silent,
		}},
		UserRun:            sessionmonitor.Value[bool]{V: s.UserRun},
		LastUserRunAt:      sessionmonitor.Value[time.Time]{V: s.LastUserRunAt},
		UserStop:           sessionmonitor.Value[bool]{V: s.UserStop},
		NotificationStop:   sessionmonitor.Value[bool]{V: s.NotificationStop},
		Turn:               sessionmonitor.Value[sessionmonitor.TurnStamps]{V: sessionmonitor.TurnStamps(s.Turn)},
		HarnessTitle:       sessionmonitor.Value[string]{V: s.HarnessTitle},
		LastModelRequestAt: sessionmonitor.Value[time.Time]{V: s.LastModelRequestAt},
		RunRecord:          sessionmonitor.Value[sessionmonitor.RunRecord]{V: sessionmonitor.RunRecord{ID: s.DriverRunID, Path: s.DriverPath}},
	}
	if s.AutoSettle != nil {
		view.AutoSettle = sessionmonitor.Value[sessionmonitor.AutoSettleView]{V: sessionmonitor.AutoSettleView{
			FiresAt:      s.AutoSettle.FiresAt,
			Held:         s.AutoSettle.Held,
			DismissArmed: s.AutoSettle.DismissArmed,
		}}
	}
	if s.Branch != nil {
		view.Branch = sessionmonitor.Value[attngit.BranchInfo]{V: attngit.BranchInfo{
			Branch:     s.Branch.Branch,
			IsWorktree: s.Branch.IsWorktree,
			MainRepo:   s.Branch.MainRepo,
			Repository: s.Branch.Repository,
			Origin:     s.Branch.Origin,
		}}
	}
	return view
}

func sessionRuntimeFact(name string, session protocol.SessionID, view sessionmonitor.View, settledBy sessionmonitor.Settler) store.BusEvent {
	return busFactJSON(name, string(session), sessionRuntimeFactPayload{
		SettledBy: settledBy,
		Snapshot:  runtimeSnapshotOf(view),
	})
}

func decodeSessionRuntimeFact(ev bus.Event) (sessionRuntimeFactPayload, bool) {
	if len(bytes.TrimSpace(ev.Payload)) == 0 {
		return sessionRuntimeFactPayload{}, false
	}
	var payload sessionRuntimeFactPayload
	if err := json.Unmarshal(ev.Payload, &payload); err != nil {
		return sessionRuntimeFactPayload{}, false
	}
	return payload, payload.Snapshot != nil
}

func (d *Daemon) sessionRuntimeFactPayload(session protocol.SessionID) any {
	if view, ok := d.sessionRuntimeView(session); ok {
		return sessionRuntimeFactPayload{Snapshot: runtimeSnapshotOf(view)}
	}
	return nil
}

func (d *Daemon) sessionStateChangedEvent(session protocol.SessionID) bus.Event {
	return busEventJSON(FactSessionStateChanged, string(session), d.sessionRuntimeFactPayload(session))
}

func (d *Daemon) sessionEventView(session protocol.SessionID, ev bus.Event) (sessionmonitor.View, bool) {
	if payload, ok := decodeSessionRuntimeFact(ev); ok {
		return payload.Snapshot.toView(), true
	}
	return d.sessionRuntimeView(session)
}
