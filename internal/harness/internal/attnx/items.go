package attnx

import (
	"encoding/json"
	"fmt"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/approvaljudge"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness/internal/approval"
	"github.com/victorarias/attn/internal/harness/internal/chat"
)

const (
	bash  = "bash"
	read  = "read"
	write = "write"
	edit  = "edit"

	codemode = "codemode"
	stopTool = "stop"
)

const (
	everyTool = "*"
	answered  = "answered"
	signedOut = "signedOut"
)

var fileTools = []string{read, write, edit}

var toolKinds = map[string]chatlog.ToolKind{
	bash:     chatlog.ToolExecute,
	codemode: chatlog.ToolExecute,
	read:     chatlog.ToolRead,
	write:    chatlog.ToolEdit,
	edit:     chatlog.ToolEdit,
}

func (fx *effects) item(id string, it item) {
	if entryOf(id) <= fx.s.Ended {
		return
	}
	switch it.Kind {
	case "user":
		fx.read(it.Request)
	case "text":
		fx.say(id, chatlog.KindAssistant, it.Text)
	case "thinking":
		fx.say(id, chatlog.KindReasoning, it.Text)
	case "call":
		fx.call(id, it)
	case "background":
		fx.commandEnded(chat.CallID(fx.s.Session, it.Call), statusOf(it.End))
	case "compaction":
		fx.compaction(id, it)
	case "end":
		fx.runEnded(id, it)
	}
}

func entryOf(id string) int64 {
	entry, _ := strconv.ParseInt(id[:strings.IndexAny(id+".", "./")], 10, 64)
	return entry
}

func textOf(id string) (answer int64, n int, ok bool) {
	of, index, ok := strings.Cut(id, ".")
	if !ok {
		return 0, 0, false
	}
	answer, err := strconv.ParseInt(of, 10, 64)
	if err != nil {
		return 0, 0, false
	}
	n, err = strconv.Atoi(index)
	return answer, n, err == nil
}

func (fx *effects) began() { fx.m.turn.BeginOwn(false) }

func (fx *effects) beganItself() {
	if !fx.m.turn.Open {
		id := fmt.Sprintf("own/%s/%d", fx.st.Agent.ID, fx.got.End)
		fx.st.Change(chatlog.Add{ID: id, Data: chatlog.Assistant{At: fx.at()}})
	}
	fx.began()
}

func (fx *effects) goesOnWithWords(end string) bool {
	goesOn := end == answered || end == compactDone || end == compactNone
	return goesOn && slices.ContainsFunc(fx.s.Sending, func(s sending) bool { return s.Mode != steers })
}

func (fx *effects) answerIs(answer int64) {
	if fx.s.Answer != answer {
		fx.s.Answer, fx.s.Said = answer, nil
	}
}

func words(kind chatlog.Kind, text string, at int64) chatlog.Data {
	if kind == chatlog.KindReasoning {
		return chatlog.Reasoning{Text: text, At: at}
	}
	return chatlog.Assistant{Text: text, At: at}
}

func (fx *effects) say(id string, kind chatlog.Kind, text string) {
	answer, n, ok := textOf(id)
	if !ok {
		return
	}
	fx.began()
	fx.answerIs(answer)
	for len(fx.s.Said) <= n {
		fx.s.Said = append(fx.s.Said, said{Entry: "m/" + fx.s.Session + "/" + id, Kind: kind})
	}
	was := &fx.s.Said[n]
	if was.At != 0 && (was.Blank || was.Kind != kind) {
		fx.takeBack(n)
		was.Entry, was.At = was.Entry+"/again", 0
	}
	was.Kind = kind
	fx.write(n, text)
}

func (fx *effects) write(n int, text string) {
	was := &fx.s.Said[n]
	switch {
	case was.At != 0:
		fx.st.Change(chatlog.Set{ID: was.Entry, Data: words(was.Kind, text, was.At)})
	case text != "":
		was.At = fx.at()
		fx.st.Change(chatlog.Add{ID: was.Entry, Data: words(was.Kind, text, was.At)})
	}
	was.Blank = text == ""
}

func (fx *effects) takeBack(n int) {
	if !fx.s.Said[n].Blank {
		fx.write(n, "")
	}
}

func (fx *effects) answer(answer int64, texts int) {
	if fx.s.Answer != answer {
		return
	}
	for n := texts; n < len(fx.s.Said); n++ {
		fx.takeBack(n)
	}
}

func (fx *effects) text(id string, at int, text string) {
	if answer, n, ok := textOf(id); ok {
		switch {
		case fx.s.Answer != answer || n >= len(fx.s.Said):
		case at == 0:
			fx.write(n, text)
		default:
			fx.st.Change(chatlog.Append{ID: fx.s.Said[n].Entry, Text: text})
		}
		return
	}
	entry := chat.CallID(fx.s.Session, id)
	call, known := fx.known(entry)
	if !known {
		return
	}
	if at > 0 {
		text = call.Output.Text + text
	}
	call.Output = chat.Bound(text, true)
	fx.put(entry, call, true)
}

func (fx *effects) known(entry string) (chatlog.Call, bool) {
	call, found, err := fx.m.tail.Call(fx.m.h.host.Life().Context(), fx.m.c, entry)
	if err != nil {
		fx.fail(err)
		return chatlog.Call{}, false
	}
	return call, found
}

func (fx *effects) put(entry string, call chatlog.Call, known bool) {
	if known {
		fx.st.Change(chatlog.Set{ID: entry, Data: call})
	} else {
		fx.st.Change(chatlog.Add{ID: entry, Data: call})
	}
	fx.m.tail.PutCall(entry, call)
}

func (fx *effects) call(id string, it item) {
	fx.began()
	entry := chat.CallID(fx.s.Session, id)
	call, known := fx.known(entry)
	if !known {
		call = fx.newCall(it)
	}
	wasRunning := call.Status == chatlog.CallRunning
	if it.Status == "done" {
		call.Status, call.Ended = statusOf(it.End), fx.at()
		call.Output = chat.Bound(it.Text, call.Tool == chatlog.ToolExecute)
		if it.Details.Patch != "" {
			call.Diff = diffOf(it.Details.Patch)
		}
	} else {
		call.Output = chat.Bound(it.Text, true)
	}
	fx.put(entry, call, known)
	switch {
	case it.Status == "asking":
		fx.ask(id, entry, call)
	default:
		fx.decided(entry)
	}
	if wasRunning && call.Status == chatlog.CallDone {
		fx.m.c.ReportTool(call)
	}
}

func (fx *effects) newCall(it item) chatlog.Call {
	call := chatlog.Call{Tool: chatlog.ToolOther, Name: it.Tool, Status: chatlog.CallRunning, Input: it.Arguments, Subject: chat.Subject(it.Arguments), Started: fx.at()}
	if kind, ok := toolKinds[it.Tool]; ok {
		call.Tool = kind
	}
	if server, tool, ok := chat.ParseMCPName(it.Tool); ok {
		call.Server, call.Title = server, tool
	}
	if it.By != "" {
		call.Parent = chat.CallID(fx.s.Session, it.By)
	}
	var program struct {
		Code string `json:"code"`
	}
	if it.Tool == codemode && json.Unmarshal(it.Arguments, &program) == nil {
		call.Subject = program.Code
	}
	var file struct {
		Path    string `json:"path"`
		Content string `json:"content"`
	}
	if slices.Contains(fileTools, it.Tool) && json.Unmarshal(it.Arguments, &file) == nil && file.Path != "" {
		call.Paths = []string{file.Path}
		if it.Tool == write {
			call.Diff = chat.Diff("", file.Content)
		}
	}
	return call
}

func (fx *effects) background(calls []string) {
	fx.s.Background = nil
	for _, id := range calls {
		entry := chat.CallID(fx.s.Session, id)
		task := chatlog.BackgroundTask{ID: entry, Kind: chatlog.BackgroundCommand}
		if call, known := fx.known(entry); known {
			task.Description, task.Started = call.Subject, call.Started
		}
		fx.s.Background = append(fx.s.Background, task)
	}
}

func (fx *effects) commandEnded(entry string, status chatlog.CallStatus) {
	id := "background/" + entry
	if _, said, err := fx.m.c.Log().Entry(fx.m.h.host.Life().Context(), id); err != nil || said {
		fx.fail(err)
		return
	}
	what := "A command"
	if call, known := fx.known(entry); known && call.Subject != "" {
		what = call.Subject
	}
	how := "failed"
	switch status {
	case chatlog.CallDone:
		how = "finished"
	case chatlog.CallInterrupted:
		how = "was interrupted"
	}
	fx.st.Change(chatlog.Add{ID: id, Data: chatlog.Notice{Event: chatlog.NoticeBackground, Text: what + " " + how, At: fx.at()}})
}

func statusOf(end string) chatlog.CallStatus {
	switch end {
	case "done":
		return chatlog.CallDone
	case "interrupted", "aborted":
		return chatlog.CallInterrupted
	}
	return chatlog.CallFailed
}

type held struct {
	Call string `json:"call"`
}

func (fx *effects) ask(id, entry string, call chatlog.Call) {
	if slices.ContainsFunc(fx.st.Holds(), func(h chatlog.Hold) bool { return h.Call == entry && !fx.st.Released(entry) }) {
		return
	}
	if was := call.Approval; was != nil {
		switch was.State {
		case chatlog.ApprovalAllowed:
			fx.send(decide{Call: id, decision: decision{Decision: "allow"}})
			return
		case chatlog.ApprovalRefused:
			fx.send(decide{Call: id, decision: decision{Decision: "refuse", Words: approval.Refuse(fx.st.Person().Name, was.Words).Text}})
			return
		}
	}
	request, err := json.Marshal(held{Call: id})
	if err != nil {
		fx.fail(err)
		return
	}
	approval.Ask(fx.st, fx.m.h.host, fx.m.c.ID(), entry, subjectOf(call), "", request, port{fx})
}

func (fx *effects) decided(entry string) {
	for _, h := range fx.st.Holds() {
		if h.Call == entry {
			approval.Withdraw(fx.st, entry, port{fx})
		}
	}
}

func subjectOf(call chatlog.Call) *approvaljudge.Call {
	if call.Name == bash {
		return approval.Shell(call.Input, "command")
	}
	return approval.Tool(call.Name)
}

type port struct{ fx *effects }

func (p port) Answer(request json.RawMessage, d approval.Decision) {
	var asked held
	if err := json.Unmarshal(request, &asked); err != nil {
		p.fx.fail(err)
		return
	}
	switch d := d.(type) {
	case approval.AllowOnce:
		p.fx.send(decide{Call: asked.Call, decision: decision{Decision: "allow"}})
	case approval.Refusal:
		p.fx.send(decide{Call: asked.Call, decision: decision{Decision: "refuse", Words: d.Text}})
	}
}

func (p port) Show(entry string, a chatlog.Approval) {
	call, known := p.fx.known(entry)
	if !known {
		return
	}
	call.Approval = &a
	p.fx.put(entry, call, true)
}

func diffOf(patch string) *chatlog.Diff {
	_, hunks, _ := strings.Cut(patch, "\n@@")
	var lines []string
	for line := range strings.Lines("@@" + hunks) {
		if strings.HasPrefix(line, "@@") || strings.HasPrefix(line, "\\") {
			continue
		}
		lines = append(lines, strings.TrimSuffix(line, "\n"))
	}
	return chat.Patch(lines)
}

func (fx *effects) runEnded(id string, it item) {
	fx.s.Ended = entryOf(id)
	if !fx.m.turn.Open || fx.goesOnWithWords(it.End) {
		return
	}
	for _, h := range fx.st.Holds() {
		approval.Withdraw(fx.st, h.Call, port{fx})
	}
	end := chatlog.End{Outcome: chatlog.Failed, StopReason: it.End, Message: it.Detail}
	switch it.End {
	case answered, compactDone:
		end.Outcome, end.StopReason, end.Message = chatlog.Answered, "", ""
	case "aborted":
		end.Outcome = chatlog.Interrupted
	case "interrupted":
		end.Outcome, end.Calls = chatlog.CutShort, fx.m.tail.Unreturned(fx.s.Session)
	case signedOut:
		end.Reason = chatlog.ReasonSignedOut
	}
	if end.Outcome == chatlog.Failed && end.Message == "" {
		end.Message = fmt.Sprintf("attnx ended the run: %s", it.End)
	}
	if u := it.Usage; u.total() > 0 {
		end.Usage = &chatlog.Usage{Input: u.Input, Output: u.Output, CachedRead: u.CacheRead, CachedWrite: u.CacheWrite}
	}
	if used, size := it.Context.total(), fx.config.window(fx.st.Applied.Model); used > 0 && size > 0 {
		end.Context = &chatlog.Context{Used: used, Size: size}
	}
	fx.end("end/"+fx.s.Session+"/"+id, end)
	if (it.End == "modelError" || it.End == signedOut) && len(fx.s.Background) == 0 {
		fx.st.Stop()
	}
}
