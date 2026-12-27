package garden

import (
	"slices"
)

type Verb string

const (
	VerbTend    Verb = "tend"
	VerbPark    Verb = "park"
	VerbHarvest Verb = "harvest"
	VerbWither  Verb = "wither"
	VerbReplant Verb = "replant"
)

var Verbs = []Verb{VerbTend, VerbPark, VerbHarvest, VerbWither, VerbReplant}

type move struct {
	to          string
	from        []string
	claims      bool
	needsReason bool
	keepsReason bool
}

var moves = map[Verb]move{
	VerbTend: {
		to:     StatusGrowing,
		from:   []string{StatusPlanted, StatusParked, StatusGrowing},
		claims: true,
	},
	VerbPark: {
		to:   StatusParked,
		from: []string{StatusPlanted, StatusGrowing},
	},
	VerbHarvest: {
		to:          StatusHarvested,
		from:        []string{StatusPlanted, StatusGrowing, StatusParked},
		needsReason: true,
		keepsReason: true,
	},
	VerbWither: {
		to:          StatusWithered,
		from:        []string{StatusPlanted, StatusGrowing, StatusParked},
		keepsReason: true,
	},
	VerbReplant: {
		from: []string{StatusHarvested, StatusWithered, StatusParked, StatusGrowing},
		to:   StatusPlanted,
	},
}

type LifecycleMove struct {
	Verb   Verb
	To     string
	From   []string
	Claims bool
}

func LifecycleMoves() []LifecycleMove {
	out := make([]LifecycleMove, 0, len(Verbs))
	for _, verb := range Verbs {
		m := moves[verb]
		out = append(out, LifecycleMove{
			Verb:   verb,
			To:     m.to,
			From:   slices.Clone(m.from),
			Claims: m.claims,
		})
	}
	return out
}

const (
	NoteKindNote    = "note"
	NoteKindHandoff = "handoff"
	NoteKindAttach  = "attach"
	NoteKindDetach  = "detach"
	NoteKindCheck   = "check"
	NoteKindEdit    = "edit"
	NoteKindMove    = "move"
	NoteKindLink    = "link"
	NoteKindAnswer  = "answer"

	NoteKindAuthorization = "authorization"
)

var EntryKinds = []string{NoteKindNote, NoteKindHandoff, NoteKindAttach, NoteKindDetach, NoteKindCheck, NoteKindEdit, NoteKindMove, NoteKindLink, NoteKindAnswer, NoteKindAuthorization}

const (
	MaxNoteBytes   = 32 << 10
	MaxReasonChars = 400
)
