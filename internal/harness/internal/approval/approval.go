package approval

import (
	"encoding/json"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/setting"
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

func On(host harness.Host) bool { return setting.ParseBool(host.Setting(setting.ChatApprovalsEnabled)) }

func Ask(st *chat.Step, on bool, call string, request json.RawMessage, port Port) {
	if !on {
		port.Answer(request, AllowOnce{})
		return
	}
	st.Hold(call, request)
	port.Show(call, chatlog.Approval{State: chatlog.ApprovalWaiting})
}

func Answer(st *chat.Step, port Port) {
	person := chat.Person().Name
	for _, h := range st.Held {
		if h.Answer.Choice == "" || st.Released(h.Call) {
			continue
		}
		shown := chatlog.Approval{Choice: h.Answer.Choice, Words: h.Answer.Words}
		switch h.Answer.Choice {
		case chatlog.ChoiceNow:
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
