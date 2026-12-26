package chatlog

import (
	"encoding/json"
	"fmt"
	"slices"

	"github.com/victorarias/attn/internal/protocol"
)

type Kind string

const (
	KindUser      Kind = "user"
	KindAssistant Kind = "assistant"
	KindReasoning Kind = "reasoning"
	KindCall      Kind = "call"
	KindNotice    Kind = "notice"
	KindEnd       Kind = "end"
	KindCard      Kind = "card"
	KindAttn      Kind = "attn"
)

type Data interface{ Kind() Kind }

var runKinds = []Kind{KindUser, KindAttn, KindAssistant, KindReasoning, KindCall}

func InRun(d Data) bool { return slices.Contains(runKinds, d.Kind()) }

// IsTakenBack holds for words that the agent took back, as when it starts an answer again after its model's service
// failed. An entry cannot go, so it stays with no words.
func IsTakenBack(d Data) bool {
	switch d := d.(type) {
	case Assistant:
		return d.Text == ""
	case Reasoning:
		return d.Text == ""
	}
	return false
}

type Entry struct {
	Seq     int64
	ID      string
	Changed int64
	Data    Data
}

type Author struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

type User struct {
	Input  string `json:"input"`
	Author Author `json:"author"`
	Text   string `json:"text"`
	Ask    string `json:"ask,omitempty"`
	// Shown is what a person wrote, when the agent read more than that as Text.
	Shown string `json:"shown,omitempty"`
	At    int64  `json:"at"`

	Pictures []protocol.ChatPicture `json:"pictures,omitempty"`
}

// Attn is what attn handed the agent, which no person wrote.
type Attn struct {
	Input string            `json:"input"`
	From  protocol.ChatFrom `json:"from"`
	Text  string            `json:"text"`
	// Held: the person reads the words of the run that this starts once the run has ended, because the agent may hide them.
	Held bool  `json:"held,omitempty"`
	At   int64 `json:"at"`
}

type Assistant struct {
	Text string `json:"text"`
	// Sent: the bot sent it with say.
	Sent bool  `json:"sent,omitempty"`
	At   int64 `json:"at"`
}

type Reasoning struct {
	Text string `json:"text"`
	At   int64  `json:"at"`
}

type ToolKind string

const (
	ToolRead    ToolKind = "read"
	ToolEdit    ToolKind = "edit"
	ToolExecute ToolKind = "execute"
	ToolSearch  ToolKind = "search"
	ToolFetch   ToolKind = "fetch"
	ToolAgent   ToolKind = "agent"
	ToolPlan    ToolKind = "plan"
	ToolOther   ToolKind = "other"
)

type CallStatus string

const (
	CallRunning     CallStatus = "running"
	CallDone        CallStatus = "done"
	CallFailed      CallStatus = "failed"
	CallInterrupted CallStatus = "interrupted"
)

type Call struct {
	Tool     ToolKind        `json:"tool"`
	Name     string          `json:"name"`
	Server   string          `json:"server,omitempty"`
	Title    string          `json:"title,omitempty"`
	Subject  string          `json:"subject,omitempty"`
	Paths    []string        `json:"paths,omitempty"`
	Status   CallStatus      `json:"status"`
	Input    json.RawMessage `json:"input,omitempty"`
	Diff     *Diff           `json:"diff,omitempty"`
	Output   Output          `json:"output"`
	Started  int64           `json:"started"`
	Ended    int64           `json:"ended,omitempty"`
	Task     string          `json:"task,omitempty"`
	Approval *Approval       `json:"approval,omitempty"`
	// Parent is the id of the call entry whose subagent or program made this call.
	Parent string `json:"parent,omitempty"`
}

type ApprovalState string

const (
	ApprovalWaiting   ApprovalState = "waiting"
	ApprovalAllowed   ApprovalState = "allowed"
	ApprovalRefused   ApprovalState = "refused"
	ApprovalCancelled ApprovalState = "cancelled"
)

type ApprovalChoice string

const (
	ChoiceNow       ApprovalChoice = "now"
	ChoiceSession   ApprovalChoice = "session"
	ChoiceAlways    ApprovalChoice = "always"
	ChoiceRefuse    ApprovalChoice = "refuse"
	ChoiceCancelled ApprovalChoice = "cancelled"
)

type Approval struct {
	State    ApprovalState          `json:"state"`
	Tool     string                 `json:"tool,omitempty"`
	Commands [][]string             `json:"commands,omitempty"`
	Choices  [][]int                `json:"choices,omitempty"`
	Pick     int                    `json:"pick,omitempty"`
	Choice   ApprovalChoice         `json:"choice,omitempty"`
	Rule     *protocol.ApprovalRule `json:"rule,omitempty"`
	Words    string                 `json:"words,omitempty"`
	Reason   string                 `json:"reason,omitempty"`
}

type Diff struct {
	Added     int    `json:"added"`
	Removed   int    `json:"removed"`
	Patch     string `json:"patch"`
	Truncated bool   `json:"truncated,omitempty"`
}

type Output struct {
	Text      string `json:"text"`
	Truncated bool   `json:"truncated,omitempty"`
	FirstLine int    `json:"first_line,omitempty"`
}

type NoticeEvent string

const (
	NoticeInterrupted      NoticeEvent = "interrupted"
	NoticeContinued        NoticeEvent = "continued"
	NoticeModel            NoticeEvent = "model"
	NoticeCompacted        NoticeEvent = "compacted"
	NoticeReset            NoticeEvent = "reset"
	NoticeBackground       NoticeEvent = "background"
	NoticeInfo             NoticeEvent = "info"
	NoticeCompacting       NoticeEvent = "compacting"
	NoticeCompactionFailed NoticeEvent = "compaction_failed"
	NoticeInstructions     NoticeEvent = "instructions"
	NoticeCommands         NoticeEvent = "commands"
	// NoticeHidden: the agent hid the words of its open run from the person.
	NoticeHidden NoticeEvent = "hidden"
	// NoticeReported: a routine's run reported Text to its bot.
	NoticeReported NoticeEvent = "reported"
)

type CompactTrigger string

const (
	CompactIdle    CompactTrigger = "idle"
	CompactFull    CompactTrigger = "full"
	CompactRequest CompactTrigger = "request"
	CompactReturn  CompactTrigger = "return"
)

type Compaction struct {
	Trigger CompactTrigger `json:"trigger"`
	Before  int64          `json:"before,omitempty"`
	After   int64          `json:"after,omitempty"`
	Message string         `json:"message,omitempty"`
}

type SlashCommand struct {
	Name string `json:"name"`
	// Kind is empty when the harness does not say.
	Kind        protocol.ChatSlashCommandKind `json:"kind,omitempty"`
	Description string                        `json:"description,omitempty"`
	Hint        string                        `json:"hint,omitempty"`
}

type SlashCommands struct {
	Harness string         `json:"harness,omitempty"`
	Items   []SlashCommand `json:"items,omitempty"`
}

type Notice struct {
	Event        NoticeEvent    `json:"event"`
	Author       *Author        `json:"author,omitempty"`
	Text         string         `json:"text"`
	RequestID    string         `json:"request_id,omitempty"`
	Withdrawn    []Withdrawn    `json:"withdrawn,omitempty"`
	Model        *Model         `json:"model,omitempty"`
	Compaction   *Compaction    `json:"compaction,omitempty"`
	Instructions *int           `json:"instructions,omitempty"`
	Commands     *SlashCommands `json:"commands,omitempty"`
	// ByAttn: attn's input started the run that the person continued.
	ByAttn bool  `json:"by_attn,omitempty"`
	At     int64 `json:"at"`
}

func (n Notice) Compacting() bool { return n.Event == NoticeCompacting && n.Compaction != nil }

type Model struct {
	Harness string `json:"harness"`
	ID      string `json:"id"`
	Effort  string `json:"effort,omitempty"`
}

func (n Notice) Quiet() bool {
	return n.Event == NoticeHidden || n.Event == NoticeReported || (n.Model != nil || n.Instructions != nil || n.Event == NoticeCommands) && n.Author == nil && n.Text == ""
}

type Withdrawn struct {
	Input    string                 `json:"input"`
	Author   Author                 `json:"author"`
	Text     string                 `json:"text"`
	Pictures []protocol.ChatPicture `json:"pictures,omitempty"`
}

type Outcome string

const (
	Answered    Outcome = "answered"
	Interrupted Outcome = "interrupted"
	Failed      Outcome = "failed"
	// CutShort: the agent's process was gone before the run ended. Calls names the calls that had started and not
	// returned.
	CutShort Outcome = "cut_short"
	// NoReply: the agent answered attn's input with nothing for the person to read. Only a commit gives it, in place of
	// Answered.
	NoReply Outcome = "no_reply"
)

// ReasonSignedOut is the Reason of a run that ended because its agent asks for a sign-in first.
const ReasonSignedOut = "signed_out"

// ReasonRateLimited is the Reason of a run that ended because its agent reached a usage limit, which RateLimit names.
const ReasonRateLimited = "rate_limited"

// Completed: the agent ended the run by itself, with or without something to show.
func (o Outcome) Completed() bool { return o == Answered || o == NoReply }

// End is how a run ended. When its agent did not start, NotStarted holds and Message is the error alone.
type End struct {
	Outcome        Outcome    `json:"outcome"`
	StopReason     string     `json:"stop_reason,omitempty"`
	Message        string     `json:"message,omitempty"`
	Reason         string     `json:"reason,omitempty"`
	NotStarted     bool       `json:"not_started,omitempty"`
	RateLimit      *RateLimit `json:"rate_limit,omitempty"`
	Calls          []string   `json:"calls,omitempty"`
	Usage          *Usage     `json:"usage,omitempty"`
	Cost           *Cost      `json:"cost,omitempty"`
	Context        *Context   `json:"context,omitempty"`
	CacheExpiresAt int64      `json:"cache_expires_at,omitempty"`
	Model          string     `json:"model,omitempty"`
	Harness        string     `json:"harness,omitempty"`
	// Shows is Applied.Shows of the agent that ran it. Empty reads as all.
	Shows string `json:"shows,omitempty"`
	At    int64  `json:"at"`
}

// Why is Message as a sentence that stands without the run it ended.
func (e End) Why() string {
	if e.NotStarted {
		return "attn could not start the agent: " + e.Message
	}
	return e.Message
}

type RateLimit struct {
	Name     string `json:"name,omitempty"`
	ResetsAt int64  `json:"resets_at,omitempty"`
}

type Usage struct {
	Input       int64 `json:"input"`
	Output      int64 `json:"output"`
	CachedRead  int64 `json:"cached_read,omitempty"`
	CachedWrite int64 `json:"cached_write,omitempty"`
}

type Cost struct {
	Amount   float64 `json:"amount"`
	Currency string  `json:"currency"`
}

type Card struct {
	Module  string          `json:"module"`
	Screen  string          `json:"screen"`
	Subject json.RawMessage `json:"subject,omitempty"`
	Text    string          `json:"text"`
	Run     string          `json:"run,omitempty"`
	At      int64           `json:"at"`
	// ByAgent: the chat's agent put it there to show the user something. Any other card is a record that attn keeps.
	ByAgent bool `json:"by_agent,omitempty"`
}

type Context struct {
	Used int64 `json:"used"`
	Size int64 `json:"size"`
}

func (User) Kind() Kind      { return KindUser }
func (Assistant) Kind() Kind { return KindAssistant }
func (Reasoning) Kind() Kind { return KindReasoning }
func (Call) Kind() Kind      { return KindCall }
func (Notice) Kind() Kind    { return KindNotice }
func (End) Kind() Kind       { return KindEnd }
func (Card) Kind() Kind      { return KindCard }
func (Attn) Kind() Kind      { return KindAttn }

func decodeData(kind Kind, raw []byte) (Data, error) {
	switch kind {
	case KindUser:
		return decodeAs[User](raw)
	case KindAssistant:
		return decodeAs[Assistant](raw)
	case KindReasoning:
		return decodeAs[Reasoning](raw)
	case KindCall:
		return decodeAs[Call](raw)
	case KindNotice:
		return decodeAs[Notice](raw)
	case KindEnd:
		return decodeAs[End](raw)
	case KindCard:
		return decodeAs[Card](raw)
	case KindAttn:
		return decodeAs[Attn](raw)
	}
	return nil, fmt.Errorf("unknown entry kind %q", kind)
}

func decodeAs[T Data](raw []byte) (Data, error) {
	var data T
	err := json.Unmarshal(raw, &data)
	return data, err
}

func appendText(data Data, text string) (Data, bool) {
	switch d := data.(type) {
	case Assistant:
		d.Text += text
		return d, true
	case Reasoning:
		d.Text += text
		return d, true
	case Call:
		d.Output.Text += text
		return d, true
	}
	return data, false
}
