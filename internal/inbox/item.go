package inbox

import (
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

type Kind string

const (
	SeedUpdate        Kind = "garden_seed"
	PeerMessage       Kind = "peer_message"
	QuickCapture      Kind = "quick_capture"
	AskAnswer         Kind = "ask_answer"
	Authorization     Kind = "authorization"
	Notice            Kind = "maintenance_prompt"
	AutomationMessage Kind = "automation"
	ViewAnswers       Kind = "view_answers"
	SurfaceAnswers    Kind = "surface_answers"
	ArtifactComments  Kind = "artifact_comments"
)

func UsersVoice(kind Kind, peer *Message) bool {
	switch kind {
	case AskAnswer, QuickCapture, Authorization, ViewAnswers, SurfaceAnswers, ArtifactComments:
		return true
	case PeerMessage:
		return peer != nil && peer.AsUser
	}
	return false
}

func Typed(kind Kind, peer *Message) bool {
	return UsersVoice(kind, peer) || kind == PeerMessage && peer != nil && peer.Turn != ""
}

const (
	DefaultInboxLimit = 20
	MaxInboxLimit     = 50
)

type Item struct {
	ID     string
	To     who.Address
	Kind   Kind
	Text   string
	Hint   string
	Source string
	Key    string
	Notice *protocol.SupervisorNotice
}

type Message struct {
	ID        string
	Sender    who.Party
	Body      string
	CreatedAt string
	Turn      protocol.PeerTurn
	AsUser    bool
}

type State string

const (
	StateQueued   State = "queued"
	StateNotified State = "notified"
	StateRead     State = "read"
)

type PeerRecord struct {
	To          who.Address
	Message     Message
	ReadBy      protocol.SessionID
	NotifiedAt  string
	ReadAt      string
	DeliveredAs protocol.PeerTurn
	TurnLapse   string
	Held        bool
}

func (r PeerRecord) State() State {
	if r.ReadAt != "" && !r.Held {
		return StateRead
	}
	if r.NotifiedAt != "" {
		return StateNotified
	}
	return StateQueued
}

type PeerGuardCounts struct {
	DuplicateFromSender bool
	FromSenderInWindow  int
	UnreadForRecipient  int
}
