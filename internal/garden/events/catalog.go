package events

import (
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
)

const (
	NamePlanted               = "garden.seed.planted"
	NameTended                = "garden.seed.tended"
	NameParked                = "garden.seed.parked"
	NameHarvested             = "garden.seed.harvested"
	NameWithered              = "garden.seed.withered"
	NameReplanted             = "garden.seed.replanted"
	NameBodyEdited            = "garden.seed.body.edited"
	NameNoteAdded             = "garden.seed.note.added"
	NameArtifactChanged       = "garden.seed.artifact.changed"
	NameEdgeLinked            = "garden.seed.edge.linked"
	NameEdgeUnlinked          = "garden.seed.edge.unlinked"
	NameHarvestWhenConfigured = "garden.seed.harvest_when.configured"
	NameHarvestWhenCleared    = "garden.seed.harvest_when.cleared"
	NameUnblocked             = "garden.seed.unblocked"
	NameWorkReady             = "garden.seed.work.ready"
	BellSeedActivity          = "seed activity"
)

type CausePayload struct {
	CausedBySessionID protocol.SessionID `json:"caused_by_session_id,omitempty"`
	CausedBy          string             `json:"caused_by,omitempty"`
}

type LifecyclePayload struct {
	AttentionRequested        bool               `json:"attention_requested" required:"true"`
	CausedBySessionID         protocol.SessionID `json:"caused_by_session_id,omitempty"`
	CausedBy                  string             `json:"caused_by,omitempty"`
	DirectlyNotifiedSessionID protocol.SessionID `json:"directly_notified_session_id,omitempty"`
	DirectlyNotified          string             `json:"directly_notified,omitempty"`
}

type NoteAddedPayload struct {
	NoteID             string             `json:"note_id" required:"true"`
	AttentionRequested bool               `json:"attention_requested" required:"true"`
	CausedBySessionID  protocol.SessionID `json:"caused_by_session_id,omitempty"`
	CausedBy           string             `json:"caused_by,omitempty"`
}

type EdgePayload struct {
	EdgeKind          string             `json:"edge_kind" required:"true"`
	TargetSeedID      string             `json:"target_seed_id" required:"true"`
	CausedBySessionID protocol.SessionID `json:"caused_by_session_id,omitempty"`
	CausedBy          string             `json:"caused_by,omitempty"`
}

type HarvestWhenPayload struct {
	PullRequestID     string             `json:"pull_request_id" required:"true"`
	CausedBySessionID protocol.SessionID `json:"caused_by_session_id,omitempty"`
	CausedBy          string             `json:"caused_by,omitempty"`
}

type UnblockedPayload struct {
	BlockerSeedID     string             `json:"blocker_seed_id" required:"true"`
	CausedBySessionID protocol.SessionID `json:"caused_by_session_id,omitempty"`
	CausedBy          string             `json:"caused_by,omitempty"`
}

type WorkReadyPayload struct {
	AutomationRunID   string             `json:"automation_run_id" required:"true"`
	CausedBySessionID protocol.SessionID `json:"caused_by_session_id,omitempty"`
	CausedBy          string             `json:"caused_by,omitempty"`
}

type Vocabulary struct {
	Planted               EventType[CausePayload]
	Tended                EventType[LifecyclePayload]
	Parked                EventType[LifecyclePayload]
	Harvested             EventType[LifecyclePayload]
	Withered              EventType[LifecyclePayload]
	Replanted             EventType[LifecyclePayload]
	BodyEdited            EventType[CausePayload]
	NoteAdded             EventType[NoteAddedPayload]
	ArtifactChanged       EventType[CausePayload]
	EdgeLinked            EventType[EdgePayload]
	EdgeUnlinked          EventType[EdgePayload]
	HarvestWhenConfigured EventType[HarvestWhenPayload]
	HarvestWhenCleared    EventType[HarvestWhenPayload]
	Unblocked             EventType[UnblockedPayload]
	WorkReady             EventType[WorkReadyPayload]
	Events                EventCatalog
	Rules                 PolicySet
	Entries               EntryRules
	SeedActivity          BellDef
}

func Declarations() Vocabulary {
	seedParties := Audience("seed parties").
		Includes(CurrentTender).
		Includes(CoveringWatchers).
		Includes(CoveringTenders)
	seedActivity := Bell(BellSeedActivity).
		Notify(seedParties).
		Except(SessionThatCausedTheEvent).
		Except(SessionNotifiedDirectly).
		KeepPendingWhile(RecipientStillBelongsTo(seedParties))

	v := Vocabulary{
		Planted:               Event[CausePayload](NamePlanted),
		Tended:                Event[LifecyclePayload](NameTended),
		Parked:                Event[LifecyclePayload](NameParked),
		Harvested:             Event[LifecyclePayload](NameHarvested),
		Withered:              Event[LifecyclePayload](NameWithered),
		Replanted:             Event[LifecyclePayload](NameReplanted),
		BodyEdited:            Event[CausePayload](NameBodyEdited),
		NoteAdded:             Event[NoteAddedPayload](NameNoteAdded),
		ArtifactChanged:       Event[CausePayload](NameArtifactChanged),
		EdgeLinked:            Event[EdgePayload](NameEdgeLinked),
		EdgeUnlinked:          Event[EdgePayload](NameEdgeUnlinked),
		HarvestWhenConfigured: Event[HarvestWhenPayload](NameHarvestWhenConfigured),
		HarvestWhenCleared:    Event[HarvestWhenPayload](NameHarvestWhenCleared),
		Unblocked:             Event[UnblockedPayload](NameUnblocked),
		WorkReady:             Event[WorkReadyPayload](NameWorkReady),
		SeedActivity:          seedActivity,
	}
	v.Events = Catalog(
		v.Planted, v.Tended, v.Parked, v.Harvested, v.Withered, v.Replanted,
		v.BodyEdited, v.NoteAdded, v.ArtifactChanged,
		v.EdgeLinked, v.EdgeUnlinked,
		v.HarvestWhenConfigured, v.HarvestWhenCleared,
		v.Unblocked, v.WorkReady,
	)
	attentionRequested := BoolField[NoteAddedPayload]("attention_requested")
	lifecycleAttentionRequested := BoolField[LifecyclePayload]("attention_requested")
	v.Rules = Policies(
		On(v.Planted, Quiet()),
		On(v.Tended, Choose(lifecycleAttentionRequested, Ring(seedActivity), Quiet())),
		On(v.Parked, Choose(lifecycleAttentionRequested, Ring(seedActivity), Quiet())),
		On(v.Harvested, Choose(lifecycleAttentionRequested, Ring(seedActivity), Quiet())),
		On(v.Withered, Choose(lifecycleAttentionRequested, Ring(seedActivity), Quiet())),
		On(v.Replanted, Choose(lifecycleAttentionRequested, Ring(seedActivity), Quiet())),
		On(v.BodyEdited, Quiet()),
		On(v.NoteAdded, Choose(attentionRequested, Ring(seedActivity), Quiet())),
		On(v.ArtifactChanged, Quiet()),
		On(v.EdgeLinked, Quiet()),
		On(v.EdgeUnlinked, Quiet()),
		On(v.HarvestWhenConfigured, Ring(seedActivity)),
		On(v.HarvestWhenCleared, Ring(seedActivity)),
		On(v.Unblocked, Ring(seedActivity)),
		On(v.WorkReady, Ring(seedActivity)),
	)
	v.Entries = Entries(
		NoEntry(v.Planted, "a new seed's log starts with its first change; the edges it is planted with log on their other ends"),
		Move(v.Tended, "tended"),
		Move(v.Parked, "parked"),
		Move(v.Harvested, "harvested"),
		Move(v.Withered, "withered"),
		Move(v.Replanted, "replanted"),
		Edit(v.BodyEdited),
		NoEntry(v.NoteAdded, "the note it names is the entry"),
		NoEntry(v.ArtifactChanged, "the artifact folder watcher fires it for every file change; attach and detach write their own entries"),
		Link(v.EdgeLinked, true),
		Link(v.EdgeUnlinked, false),
		Move(v.HarvestWhenConfigured, ""),
		Move(v.HarvestWhenCleared, ""),
		Move(v.Unblocked, "ready"),
		NoEntry(v.WorkReady, "an automation run started work and the seed did not change; the run's outcome note records what it did"),
	)
	return v
}

func Change(name string) string { return strings.TrimPrefix(name, "garden.seed.") }

var changeStrengthWeakestFirst = []string{
	Change(NameNoteAdded),
	Change(NameWorkReady),
	Change(NameHarvestWhenCleared),
	Change(NameHarvestWhenConfigured),
	Change(NameTended),
	Change(NameReplanted),
	Change(NameParked),
	Change(NameUnblocked),
	Change(NameWithered),
	Change(NameHarvested),
}

func StrongerChange(held, next string) bool {
	return slices.Index(changeStrengthWeakestFirst, next) > slices.Index(changeStrengthWeakestFirst, held)
}

func ChangeCloses(change string) bool {
	return change == Change(NameHarvested) || change == Change(NameWithered)
}

func ChangeUnblocks(change string) bool { return change == Change(NameUnblocked) }

func BuildGardenModel() (*Model, Vocabulary, error) {
	vocabulary := Declarations()
	model, err := Build(vocabulary.Events, vocabulary.Rules, vocabulary.Entries)
	return model, vocabulary, err
}
