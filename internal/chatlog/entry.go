package chatlog

import (
	"encoding/json"
	"fmt"
)

// Kind names what an entry records. The timeline draws one row of the same name from each entry, except that an end
// whose outcome is Answered draws nothing.
type Kind string

const (
	KindUser      Kind = "user"
	KindAssistant Kind = "assistant"
	KindReasoning Kind = "reasoning"
	KindCall      Kind = "call"
	KindNotice    Kind = "notice"
	KindEnd       Kind = "end"
)

// Data is an entry's content; its type names its kind.
type Data interface{ Kind() Kind }

// Entry is one message, call or notice of a chat. Seq orders a chat's entries and never changes; ID is fixed by the
// writer when it adds the entry; Changed is the position of the commit that last changed it.
type Entry struct {
	Seq     int64
	ID      string
	Changed int64
	Data    Data
}

// Author is who wrote an input: two strings attn chooses, shown by name.
type Author struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

// User is an input as it was sent to the agent. It opens a run, which an End closes.
type User struct {
	Input  string `json:"input"`
	Author Author `json:"author"`
	Text   string `json:"text"`
	At     int64  `json:"at"`
}

// Assistant is what the model said. Append grows its text.
type Assistant struct {
	Text string `json:"text"`
	At   int64  `json:"at"`
}

// Reasoning is what the model thought, where its agent shows it. Append grows its text.
type Reasoning struct {
	Text string `json:"text"`
	At   int64  `json:"at"`
}

// ToolKind is what a call does, whichever agent named its tool.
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

// Call is one call of a tool. Input holds its whole arguments, and Paths the files its agent says it works on.
// Append grows its output's text. Task names the background task the call left running when it returned.
type Call struct {
	Tool    ToolKind        `json:"tool"`
	Name    string          `json:"name"`
	Title   string          `json:"title,omitempty"`
	Subject string          `json:"subject,omitempty"`
	Paths   []string        `json:"paths,omitempty"`
	Status  CallStatus      `json:"status"`
	Input   json.RawMessage `json:"input,omitempty"`
	Diff    *Diff           `json:"diff,omitempty"`
	Output  Output          `json:"output"`
	Started int64           `json:"started"`
	Ended   int64           `json:"ended,omitempty"`
	Task    string          `json:"task,omitempty"`
}

// Diff is an edit's change as unified diff lines.
type Diff struct {
	Added     int    `json:"added"`
	Removed   int    `json:"removed"`
	Patch     string `json:"patch"`
	Truncated bool   `json:"truncated,omitempty"`
}

// Output is what a call showed, as the writer bounded it.
type Output struct {
	Text      string `json:"text"`
	Truncated bool   `json:"truncated,omitempty"`
}

type NoticeEvent string

const (
	NoticeInterrupted NoticeEvent = "interrupted"
	NoticeContinued   NoticeEvent = "continued"
	NoticeModel       NoticeEvent = "model"
	NoticeCompacted   NoticeEvent = "compacted"
	NoticeReset       NoticeEvent = "reset"
)

// Notice is something that happened to the chat between its messages. An interrupted notice carries the stop's
// RequestID and the inputs the stop withdrew, oldest first. A model notice carries the model the chat runs on from
// then on; one with neither author nor text only changes how the chat stands, and draws no row.
type Notice struct {
	Event     NoticeEvent `json:"event"`
	Author    *Author     `json:"author,omitempty"`
	Text      string      `json:"text"`
	RequestID string      `json:"request_id,omitempty"`
	Withdrawn []Withdrawn `json:"withdrawn,omitempty"`
	Model     *Model      `json:"model,omitempty"`
	At        int64       `json:"at"`
}

// Model is a chat's model and effort, as its agent's provider names them. Asked: the person picked it and the agent
// has not yet said it runs on it.
type Model struct {
	Harness string `json:"harness"`
	ID      string `json:"id"`
	Effort  string `json:"effort,omitempty"`
	Asked   bool   `json:"asked,omitempty"`
}

// Quiet says the notice draws no row.
func (n Notice) Quiet() bool { return n.Model != nil && n.Author == nil && n.Text == "" }

type Withdrawn struct {
	Input  string `json:"input"`
	Author Author `json:"author"`
	Text   string `json:"text"`
}

type Outcome string

const (
	Answered    Outcome = "answered"
	Interrupted Outcome = "interrupted"
	Failed      Outcome = "failed"
	// CutShort: the agent's process was gone before the run ended. Calls names the calls that had started and not
	// returned.
	CutShort Outcome = "cut_short"
)

// ReasonSignedOut is the Reason of a run that ended because its agent asks for a sign-in first.
const ReasonSignedOut = "signed_out"

// End closes a run. Every run has exactly one.
type End struct {
	Outcome    Outcome  `json:"outcome"`
	StopReason string   `json:"stop_reason,omitempty"`
	Message    string   `json:"message,omitempty"`
	Reason     string   `json:"reason,omitempty"`
	Calls      []string `json:"calls,omitempty"`
	Usage      *Usage   `json:"usage,omitempty"`
	Cost       *Cost    `json:"cost,omitempty"`
	Context    *Context `json:"context,omitempty"`
	Model      string   `json:"model,omitempty"`
	// Harness ran the run: a chat that switches harness runs each one's session in turn.
	Harness string `json:"harness,omitempty"`
	At      int64  `json:"at"`
}

// Usage is the tokens a run spent.
type Usage struct {
	Input       int64 `json:"input"`
	Output      int64 `json:"output"`
	CachedRead  int64 `json:"cached_read,omitempty"`
	CachedWrite int64 `json:"cached_write,omitempty"`
}

// Cost is what the agent says its conversation has cost so far, not the run alone.
type Cost struct {
	Amount   float64 `json:"amount"`
	Currency string  `json:"currency"`
}

// Context is how full the model's context was at the run's end.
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
