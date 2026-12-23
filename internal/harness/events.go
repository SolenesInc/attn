package harness

import (
	"context"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
)

type Turn uint8

const (
	// TurnUnknown is a report that cannot tell, such as one whose harness went quiet.
	TurnUnknown Turn = iota
	// TurnRunning is a turn that started, or went on after an approval or a question.
	TurnRunning
	// TurnApproval waits on the user's approval.
	TurnApproval
	// TurnQuestion waits on the user's answer, asked during the turn or as it ended.
	TurnQuestion
	// TurnEnded leaves the agent at its prompt.
	TurnEnded
	// TurnPromptIdle: the harness says its prompt has waited a while for the user.
	TurnPromptIdle
	// TurnAborted: the turn stopped before it finished.
	TurnAborted
	// TurnFailed: the turn ended in an error.
	TurnFailed
)

type TurnEvent struct {
	Turn       Turn
	Epoch      string
	Seq        uint64
	Restated   bool
	Inferred   bool
	Status     bool
	Detail     string
	Stop       *Stop
	Completion int64
	Said       *string
	// Silent: the run ended with nothing for the person to read.
	Silent bool
}

type Stop struct {
	Left       *Left
	Yielded    bool
	Classifies bool
}

type Left struct {
	Running     []protocol.BackgroundTask
	PendingCron bool
}

type Reporter struct {
	session  SessionID
	terminal TerminalID
}

func FromSession(s SessionID) Reporter { return Reporter{session: s} }

func FromTerminal(t TerminalID) Reporter { return Reporter{terminal: t} }

func (r Reporter) Session() SessionID { return r.session }

func (r Reporter) Terminal() TerminalID { return r.terminal }

type Prompt struct {
	Text    string
	Live    bool
	History bool
	Titles  bool
}

type ToolUse struct {
	EditedFiles  []string
	PullRequests []string
}

type Move struct {
	Conversation    string
	Path            string
	Run             string
	ServerConfirmed bool
	Forked          bool
}

type Adoption struct {
	Parent       SessionID
	Conversation string
	Title        string
	Reopen       bool
}

type Events interface {
	Turn(r Reporter, at time.Time, e TurnEvent)
	Compacting(r Reporter, active bool, trigger string)
	Prompt(r Reporter, at time.Time, p Prompt)
	Tool(session SessionID, use ToolUse) error
	Usage(session SessionID, source string, root bool, observations []sessioncost.Observation)
	Said(session SessionID, text string)
	Replied(session SessionID)
	Named(session SessionID, title string)
	Moved(r Reporter, m Move) (wait func(context.Context) error)
	Adopted(a Adoption) (wait func(context.Context) error)
	Compaction(session SessionID, c Compaction)
	ModelCalled(session SessionID, at time.Time, call ModelCall)
	Returned(session SessionID, id, text string, turn TurnUse)
	Settled(delivery string, ring protocol.InboxRingRecord, placed bool, takenAs *protocol.PeerTurn, done func())
	Reach(session SessionID, r Reach)
	Reloaded(session SessionID)
	Left(session SessionID, to Choice)
}

type ModelCall struct {
	Provider   string
	Model      string
	Attempt    int
	Answered   bool
	Took       time.Duration
	FirstToken *time.Duration
	Usage      sessioncost.Usage
}

type CompactionResult uint8

const (
	Compacted CompactionResult = iota
	CompactionFailed
	// CompactionBusy: the compact met a running turn; attn places it again at the turn's end.
	CompactionBusy
	// CompactionReady: the turn a busy compact met has ended, so attn places the compact again now.
	CompactionReady
)

type Compaction struct {
	Input       string
	Result      CompactionResult
	Reason      string
	TurnUnknown bool
}
