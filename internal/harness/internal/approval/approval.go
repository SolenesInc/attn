package approval

import (
	"encoding/json"
	"strings"

	"github.com/victorarias/attn/internal/approvaljudge"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/protocol"
)

type Decision interface{ decision() }

type AllowOnce struct{}

type Refusal struct{ Text string }

type Cancelled struct{ Text string }

func (AllowOnce) decision() {}
func (Refusal) decision()   {}
func (Cancelled) decision() {}

type Port interface {
	Answer(request json.RawMessage, d Decision)
	Show(call string, a chatlog.Approval)
}

func Ask(st *chat.Step, host harness.Host, session harness.SessionID, call string, subject *approvaljudge.Call, reason string, request json.RawMessage, port Port) {
	if st.PermissionMode() == protocol.ChatPermissionModeYolo {
		port.Answer(request, AllowOnce{})
		return
	}
	waiting := chatlog.Approval{State: chatlog.ApprovalWaiting, Reason: reason}
	if subject != nil {
		waiting.Tool = subject.Tool
		in, err := host.ApprovalRules().InScope(session)
		if err == nil {
			waiting, err = judge(*subject, in, waiting)
		}
		if err != nil {
			host.Logf("approval: judging call %s of %s: %v", call, session, err)
		}
		if waiting.State == chatlog.ApprovalAllowed {
			port.Answer(request, AllowOnce{})
			port.Show(call, waiting)
			return
		}
	}
	st.Hold(call, request)
	port.Show(call, waiting)
}

func judge(call approvaljudge.Call, rules []protocol.ApprovalRule, waiting chatlog.Approval) (chatlog.Approval, error) {
	judging := make([]approvaljudge.Rule, len(rules))
	for i, r := range rules {
		judging[i] = approvaljudge.Rule{Tool: r.Tool, Pattern: r.Pattern}
	}
	verdict, err := approvaljudge.Judge(call, judging)
	if err != nil {
		return waiting, err
	}
	for i := range judging {
		if verdict.Rule == &judging[i] {
			return chatlog.Approval{State: chatlog.ApprovalAllowed, Rule: &rules[i]}, nil
		}
	}
	waiting.Commands, waiting.Choices, waiting.Pick = verdict.Commands, verdict.Choices, verdict.Pick
	return waiting, nil
}

func Shell(input json.RawMessage, commandKeys ...string) *approvaljudge.Call {
	return &approvaljudge.Call{Tool: approvaljudge.Shell, Command: inputText(input, commandKeys...)}
}

func Fetch(input json.RawMessage) *approvaljudge.Call {
	return &approvaljudge.Call{Tool: approvaljudge.Fetch, URL: inputText(input, "url")}
}

func Tool(name string) *approvaljudge.Call { return &approvaljudge.Call{Tool: name} }

func inputText(input json.RawMessage, keys ...string) string {
	var fields map[string]json.RawMessage
	if json.Unmarshal(input, &fields) != nil {
		return ""
	}
	for _, key := range keys {
		var text string
		if json.Unmarshal(fields[key], &text) == nil && text != "" {
			return text
		}
	}
	return ""
}

func Answer(st *chat.Step, port Port) {
	yolo := st.PermissionMode() == protocol.ChatPermissionModeYolo
	for _, h := range st.Held {
		if h.Answer.Choice == "" && yolo {
			h.Answer = chatlog.Answer{Call: h.Call, Choice: chatlog.ChoiceNow}
		}
		if h.Answer.Choice != "" {
			answer(st, port, h)
		}
	}
}

func Cancel(st *chat.Step, port Port) {
	for _, h := range st.Holds() {
		cancel(st, port, h)
	}
}

func CancelCall(st *chat.Step, call string, port Port) {
	for _, h := range st.Holds() {
		if h.Call == call {
			cancel(st, port, h)
		}
	}
}

func cancel(st *chat.Step, port Port, h chatlog.Hold) {
	if h.Answer.Choice == "" {
		h.Answer = chatlog.Answer{Call: h.Call, Choice: chatlog.ChoiceCancelled}
	}
	answer(st, port, h)
}

func answer(st *chat.Step, port Port, h chatlog.Hold) {
	if st.Released(h.Call) {
		return
	}
	person := chat.Person().Name
	shown := chatlog.Approval{Choice: h.Answer.Choice, Words: h.Answer.Words, Rule: h.Answer.Rule}
	switch h.Answer.Choice {
	case chatlog.ChoiceNow, chatlog.ChoiceSession, chatlog.ChoiceAlways:
		port.Answer(h.Request, AllowOnce{})
		shown.State = chatlog.ApprovalAllowed
	case chatlog.ChoiceRefuse:
		port.Answer(h.Request, Refuse(person, h.Answer.Words))
		shown.State = chatlog.ApprovalRefused
	default:
		port.Answer(h.Request, Cancelled{Text: person + " stopped this run."})
		shown.State = chatlog.ApprovalCancelled
	}
	port.Show(h.Call, shown)
	st.Release(h.Call)
}

func Drop(st *chat.Step, port Port) {
	for _, h := range st.Holds() {
		Withdraw(st, h.Call, port)
	}
}

func Withdraw(st *chat.Step, call string, port Port) {
	if st.Released(call) {
		return
	}
	port.Show(call, chatlog.Approval{State: chatlog.ApprovalCancelled})
	st.Release(call)
}

func Refuse(person, words string) Refusal {
	text := person + " refused this call"
	if words = strings.TrimSpace(words); words != "" {
		text += " and wrote: " + words
	}
	return Refusal{Text: text + ". Do not try it again another way. If it is still needed, ask " + person + " first."}
}
