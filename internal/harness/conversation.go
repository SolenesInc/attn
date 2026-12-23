package harness

import (
	"context"
	"errors"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

type Voice uint8

const (
	// VoiceAttn is attn's own: agent mail, heartbeats, nudges, maintenance.
	VoiceAttn Voice = iota
	// VoiceUser is the user's words: annotations, prompts the user sends, user input items (Quick Captures, ask answers, authorizations, surface answers) and peer messages sent --as-user.
	VoiceUser
)

type SessionFacts struct {
	Session  SessionID
	Harness  ID
	Kind     Kind
	Profile  string
	Lifetime Lifetime
	Terminal TerminalID

	Conversation, Path string
	Run, RunOwner      string
	Route              string
}

type Conversation interface {
	Deliver(ctx context.Context, in Input) Custody
	Compact(ctx context.Context, in Input) Custody
	CanCompact() error
}

type TurnUse uint8

const (
	// Queue waits for the running turn to end: the harness's normal delivery.
	Queue TurnUse = iota
	// Steer joins the running turn at its next step without stopping it.
	Steer
	// Interrupt stops the running turn now and starts the next one with the input.
	Interrupt
)

type Input struct {
	ID       string
	Text     string
	Pictures []protocol.SessionPlacePicture
	Voice    Voice
	// From says where attn's own input came from.
	From *protocol.ChatFrom
	// BotInstructions is the version of its bot's instructions up to which Text tells what others changed in them.
	BotInstructions *int
	Ask             string
	// Shown is what the chat shows of the user's Text, when the agent reads more than they wrote.
	Shown string
	Ring  *protocol.InboxRingRecord
	Turn  TurnUse
	// AfterTurn: the person asked for these words to wait for the running turn's end.
	AfterTurn       bool
	PendingApproval bool
	AskedInTurn     bool
}

type Outcome uint8

const (
	// Deferred: not taken now, for Reason.
	Deferred Outcome = iota
	Taken
	// Held: taken, to be typed or returned later.
	Held
	// Rejected: refused for good, for Reason.
	Rejected
	// Stopped: the user stopped the session at At, and attn's input waits StopHold from then.
	Stopped
	// NotMine: not over the harness's channel, so attn types it into the terminal.
	NotMine
)

// StopHold is how long attn's input waits after the user stops a session, unless the user's next prompt comes first. The
// user chose 5 minutes on 2026-12-05.
const StopHold = 5 * time.Minute

type Custody struct {
	Outcome   Outcome
	At        time.Time
	Reason    string
	TookAs    TurnUse
	Uncertain bool
}

func TypedConversation(compactRefusal error) Conversation { return typedConversation{compactRefusal} }

type typedConversation struct{ refusal error }

func (typedConversation) Deliver(context.Context, Input) Custody { return Custody{Outcome: NotMine} }

func (typedConversation) Compact(context.Context, Input) Custody { return Custody{Outcome: NotMine} }

func (c typedConversation) CanCompact() error { return c.refusal }

func ResumedOrTerminal(req LaunchRequest) LaunchConversation {
	if req.Conversation != "" {
		return ConversationIs(req.Conversation)
	}
	return ConversationIs(string(req.Terminal))
}

var ErrTranscriptUnavailable = errors.New("transcript unavailable")
