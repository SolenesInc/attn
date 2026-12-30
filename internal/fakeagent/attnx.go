package fakeagent

import (
	"bufio"
	"cmp"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
)

// Attnx is the chat harness the fake attnx answers for.
const Attnx = Harness("attnx")

// The fake attnx speaks the protocol of `attnx serve`, whose messages it sends in the order that attnx 4009147 sent
// them on 2026-12-22, and 73f237f those about commands in the background. It keeps its session in the file attn names,
// so a new process goes on with the run of the one before. Its model answers each message by its words:
//
//	gate <fifo>    says a line and starts a command, then holds the run until a writer opens fifo or attn stops it
//	call <n>       reads n files
//	ask <command>  runs command, for which it asks unless attn lets bash run freely, and answers with what came of it
//	program <command>
//	               calls codemode with a program that runs command as ask does, and answers with what came of it
//	leave <fifo> <script>
//	               starts a command in the background, which ends once a writer opens fifo, as interrupted when a new
//	               process goes on, or, with "next" for fifo, just before attnx takes the next message, which so crosses
//	               the start of the run that hears it. The model answers the end by script, and by how it ended with none
//	halt           calls stop, which ends each command in the background, and asks as ask does
//	limit <ms>     ends at a limit until this Unix time in milliseconds
//	notOffered     ends because the model is no longer offered
//	noCredit       ends because the balance is empty
//	unavailable    ends because the provider is unavailable right now
//	fail <fifo>    holds the run until a writer opens fifo, then reports a refused key or a failed call
//	die            says a line and ends the process, and once a new one goes on with the run answers "went on"
//	drop           ends the process before it takes the words, and a new one takes them as any others
//	full           compacts before it answers, as when the next request would be too long
//	cut            answers, and the next compaction ends the process once
//	unplaced       answers, and ends the process before it says the positions of the answer and of its end
//	problems       reports two problems with one MCP server, as attnx does when two tools have names it cannot use, and
//	               answers
//	repeat         says two answers and then the first one again, which no attnx does and attn's log refuses, and once a
//	               new process goes on with the run answers "went on"
//	lose           ends the process and takes the session's file with it
//	lose <fifo>    does the same, and the next process says that the session is gone, but refuses to open it and ends
//	               only once a writer opens fifo
//	record <script>
//	               calls attn's attn_record tool with script and answers with its result
//	model          answers "on <model> at <effort>"
//	recall         answers "I know: " and the messages that came before it in its conversation
//	say <words>    answers words, a quoted Go string
//	noted <script> answers, and from then on runs script for each message that is no script, such as what attn writes
//	anything else  answers "you said: <words>"
//
// A compaction fails while the model has said nothing, and otherwise leaves AttnxCompacted of AttnxFull tokens. It
// waits at the gate of HoldACPCompact. Its messages come in the order that attnx e72328c sent them on 2026-12-22.
//
// It holds several conversations in one file, as attnx 95e4ce1 does. While the file attnx-older is beside the program it
// is an attnx from before that: it opens the first conversation whatever attn names, and names none.
//
// Like attnx it runs OpenAI's models on a ChatGPT sign-in, and only without one on a key. With FakeAttnxRefusedKey as
// the key of its model's provider, or with none, or once EndAttnxSignIn ended the sign-in, every run ends signed out.
// The commands sign-in and sign-out do so at once, as if a browser had.
//
// It tells the kit of each command it reads, by the names below, once it has acted on it.
const (
	AttnxRefresh   = "attnx refresh"
	AttnxOpen      = "attnx open"
	AttnxRefused   = "attnx open refused"
	AttnxConfigure = "attnx configure"
	AttnxPrompt    = "attnx submit"
	AttnxSteer     = "attnx submit steer"
	AttnxCompact   = "attnx compact"
	AttnxDecide    = "attnx decide"
	AttnxWithdraw  = "attnx withdraw"
	AttnxStop      = "attnx stop"
	AttnxBeside    = "attnx askBeside"
)

// FakeAttnxRefusedKey is a key that the fake attnx's model service refuses.
const FakeAttnxRefusedKey = "sk-refused"

// FakeAttnxRestrictedKey can run a model but cannot list OpenAI's models.
const FakeAttnxRestrictedKey = "sk-missing-scopes"

// AttnxCancelled is the Text of the AttnxDecide with which a stop answers a call that waits.
const AttnxCancelled = `{"decision":"cancelled"}`

// AttnxAccount is whom a ChatGPT sign-in of the fake attnx signs in.
const AttnxAccount = "ada@example.com"

type attnxModel struct {
	provider, id      string
	window, compactAt int
}

var (
	attnxOfKeys  = []attnxModel{{"openai", "gpt-6.1-terra", 1_050_000, 272_000}, {"openai", "gpt-6-luna", 1_050_000, 272_000}}
	attnxOfPlan  = []attnxModel{{"openai", "gpt-6.2-sol", 272_000, 244_800}}
	attnxGo      = attnxModel{"opencode-go", "deepseek-v4.1-flash", 128_000, 110_000}
	attnxBalance = attnxModel{"opencode", "deepseek-v4.1-flash", 128_000, 100_000}
	attnxClaude  = attnxModel{"anthropic", "claude-opus-5-6", 1_000_000, 872_000}
)

// attnxModels are the models the fake attnx offers. OpenAI's are those of the account that is signed in, if any.
func attnxModels() []attnxModel {
	ofOpenAI := attnxOfKeys
	if attnxSignedIn() != nil {
		ofOpenAI = attnxOfPlan
	}
	offers := append(slices.Clone(ofOpenAI), attnxClaude, attnxGo, attnxBalance)
	if omitted, err := os.ReadFile(filepath.Join(programDir(), "attnx-omitted")); err == nil {
		offers = slices.DeleteFunc(offers, func(m attnxModel) bool { return string(omitted) == m.provider+"/"+m.id })
	}
	return offers
}

// attnxServed has OpenAI's models first, unless only Anthropic has a key. The fake attnx runs the first one when attn
// names none, also when its sign-in has ended.
func attnxServed() []attnxModel {
	if attnxSignedIn() != nil || attnxOfKeys[0].key() != "" || attnxClaude.key() == "" {
		return attnxModels()
	}
	return append([]attnxModel{attnxClaude}, attnxOfKeys...)
}

func (m attnxModel) answers() bool {
	if in := attnxSignedIn(); in != nil && m.provider == "openai" {
		return !in.Ended
	}
	key := m.key()
	return key != "" && key != FakeAttnxRefusedKey
}

type attnxSignIn struct {
	Email string `json:"email"`
	Ended bool   `json:"ended"`
}

func attnxSignInFile(bin string) string { return filepath.Join(bin, "attnx-chatgpt.json") }

// attnxSignedIn is nil when nobody signed in to ChatGPT, or once they signed out.
func attnxSignedIn() *attnxSignIn {
	kept, err := os.ReadFile(attnxSignInFile(programDir()))
	if err != nil {
		return nil
	}
	in := &attnxSignIn{}
	if err := json.Unmarshal(kept, in); err != nil {
		return nil
	}
	return in
}

func keepAttnxSignIn(bin string, in attnxSignIn) error {
	kept, err := json.Marshal(in)
	if err != nil {
		return err
	}
	return os.WriteFile(attnxSignInFile(bin), kept, 0o600)
}

func attnxAccount(command string) error {
	switch command {
	case "sign-in":
		return keepAttnxSignIn(programDir(), attnxSignIn{Email: AttnxAccount})
	case "sign-out":
		return os.RemoveAll(attnxSignInFile(programDir()))
	default:
		return json.NewEncoder(os.Stdout).Encode(map[string]any{"chatgpt": attnxSignedIn()})
	}
}

func (m attnxModel) key() string {
	return os.Getenv(strings.ToUpper(strings.TrimSuffix(m.provider, "-go")) + "_API_KEY")
}

// AttnxFull and AttnxCompacted are the sizes that the fake attnx gives for each compaction.
const (
	AttnxFull      = 272_008
	AttnxCompacted = 20_000
)

// AttnxTooShort is why the fake attnx does not compact a session in which the model has said nothing.
const AttnxTooShort = "The conversation is too short to be compacted."

// A run on "long" words makes many model calls. Together they spend AttnxLongRunTokens, which cost AttnxLongRunCost on
// GPT-6.1 Terra, though no call reads as much as OpenAI's long-context price starts at.
const (
	AttnxLongRunTokens = 305_000
	AttnxLongRunCost   = 0.215
)

type attnxAgent struct {
	control *rpcPeer
	path    string

	mu         sync.Mutex
	out        *json.Encoder
	setup      attnxSetup
	kept       attnxSession
	long       bool
	failure    map[string]any
	stopping   chan struct{}
	asking     map[string]chan string
	unplaced   bool
	left       *attnxLeft
	older      bool
	sentSkills bool
	lastSkills []attnxSkill
}

type attnxSkill struct {
	Name        string `json:"name"`
	Description string `json:"description,omitempty"`
}

var attnxDefaultSkills = []attnxSkill{
	{Name: "review", Description: "Review a change"},
}

func attnxSkills() []attnxSkill {
	raw, err := os.ReadFile(filepath.Join(programDir(), "attnx-skills.json"))
	if err != nil {
		return attnxDefaultSkills
	}
	var skills []attnxSkill
	if err := json.Unmarshal(raw, &skills); err != nil {
		return attnxDefaultSkills
	}
	if skills == nil {
		return []attnxSkill{}
	}
	return skills
}

type attnxSetup struct {
	Model *struct {
		Provider string `json:"provider"`
		Model    string `json:"model"`
	} `json:"model"`
	Effort       string   `json:"effort"`
	Instructions string   `json:"instructions"`
	FreeTools    []string `json:"freeTools"`
}

type attnxSession struct {
	Last    int64             `json:"last"`
	Items   []attnxItem       `json:"items"`
	Queue   []attnxMessage    `json:"queue"`
	Taken   map[string]string `json:"taken"`
	Working bool              `json:"working"`
	Words   string            `json:"words"`
	Noted   string            `json:"noted"`
	Died    bool              `json:"died"`

	Compacts bool `json:"compacts"`
	Cuts     bool `json:"cuts"`

	Background []string `json:"background"`

	// Conversation is the one that is open. Others are the rest of the file, by their numbers.
	Conversation int64                  `json:"conversation"`
	Others       map[int64]attnxSession `json:"others"`
}

type attnxLeft struct{ call, script string }

type attnxItem struct {
	ID   string         `json:"id"`
	At   int64          `json:"at"`
	Item map[string]any `json:"item"`
}

type attnxMessage struct {
	Request string   `json:"request"`
	Text    string   `json:"text"`
	Images  []string `json:"images"`
	Steers  bool     `json:"steers"`

	Compacts bool `json:"compacts"`

	// Ended is the call in the background whose end this message tells the model, and End says how it ended.
	Ended string `json:"ended"`
	End   string `json:"end"`
}

type attnxCommand struct {
	Type    string     `json:"type"`
	After   int64      `json:"after"`
	Talk    int64      `json:"conversation"`
	Fork    bool       `json:"fork"`
	Setup   attnxSetup `json:"setup"`
	Request string     `json:"request"`
	Mode    string     `json:"mode"`
	Content []struct {
		Type string `json:"type"`
		Text string `json:"text"`
		Data string `json:"data"`
	} `json:"content"`
	Call     string `json:"call"`
	Decision string `json:"decision"`
	Words    string `json:"words"`
	Question string `json:"question"`
}

func attnxRefresh() error {
	cfg, err := loadConfig(programDir())
	if err != nil {
		return err
	}
	control, err := dialControl(cfg, nil)
	if err != nil {
		return err
	}
	err = control.start().call(context.Background(), methodACPRead, ACPRead{Method: AttnxRefresh, Env: os.Environ()}, nil)
	if err != nil {
		return err
	}
	change := os.Rename(filepath.Join(programDir(), "attnx-next"), filepath.Join(programDir(), "attnx-omitted"))
	failed := map[string]string{}
	if os.Getenv("OPENAI_API_KEY") == FakeAttnxRestrictedKey {
		failed["openai"] = "openai answered 401"
	}
	return json.NewEncoder(os.Stdout).Encode(map[string]any{"changed": change == nil, "failed": failed})
}

func runAttnx() int {
	if len(os.Args) == 2 || slices.Equal(os.Args[1:], []string{"models", "--all"}) {
		var err error
		switch command := os.Args[1]; command {
		case "models":
			models := attnxModels()
			if len(os.Args) == 2 {
				models = slices.DeleteFunc(models, func(m attnxModel) bool { return strings.HasPrefix(m.provider, "opencode") })
			}
			err = json.NewEncoder(os.Stdout).Encode(attnxOffers(models))
		case "refresh":
			err = attnxRefresh()
		case "account", "sign-in", "sign-out":
			err = attnxAccount(command)
		default:
			err = fmt.Errorf("fake attnx has no command %q", command)
		}
		if err != nil {
			fmt.Fprintf(os.Stderr, "attnx: %v\n", err)
			return 1
		}
		return 0
	}
	if len(os.Args) != 5 || !slices.Equal(os.Args[1:4], []string{"serve", "--stdio", "--session"}) {
		fmt.Fprintf(os.Stderr, "attnx: fake attnx started with %q\n", os.Args)
		return 2
	}
	if attnxSignedIn() == nil && !slices.ContainsFunc(attnxModels(), func(m attnxModel) bool { return m.key() != "" }) {
		fmt.Fprintln(os.Stderr, "attnx: For OpenAI's models, sign in with ChatGPT (attnx sign-in) or set OPENAI_API_KEY. For Claude, set ANTHROPIC_API_KEY.")
		return 1
	}
	cfg, err := loadConfig(programDir())
	if err != nil {
		fmt.Fprintf(os.Stderr, "attnx: %v\n", err)
		return 1
	}
	control, err := dialControl(cfg, nil)
	if err != nil {
		fmt.Fprintf(os.Stderr, "attnx: %v\n", err)
		return 1
	}
	a := &attnxAgent{control: control.start(), path: os.Args[4], out: json.NewEncoder(os.Stdout), asking: map[string]chan string{}}
	if kept, err := os.ReadFile(a.path); err == nil {
		if err := json.Unmarshal(kept, &a.kept); err != nil {
			fmt.Fprintf(os.Stderr, "attnx: read the session: %v\n", err)
			return 1
		}
	}
	if a.kept.Taken == nil {
		a.kept.Taken = map[string]string{}
	}
	a.kept.Conversation = max(a.kept.Conversation, attnxFirst)
	reader := bufio.NewReaderSize(os.Stdin, 1<<20)
	for {
		line, err := reader.ReadBytes('\n')
		if err != nil {
			return 0
		}
		var c attnxCommand
		if err := json.Unmarshal(line, &c); err != nil {
			fmt.Fprintf(os.Stderr, "attnx: read %s: %v\n", line, err)
			return 1
		}
		if !a.handle(c) {
			return 1
		}
	}
}

func attnxOffers(models []attnxModel) []map[string]any {
	var offers []map[string]any
	for _, m := range models {
		name := strings.ToUpper(m.id)
		if m == attnxClaude {
			name = "Claude Opus 5.6"
		}
		offers = append(offers, map[string]any{"provider": m.provider, "price": map[string]float64{"input": 1, "output": 5}, "more": m == attnxBalance, "id": m.id, "name": name, "contextWindow": m.window, "compactAt": m.compactAt, "efforts": []string{"low", "medium", "high"}})
	}
	return offers
}

func (a *attnxAgent) tell(read ACPRead) {
	_ = a.control.call(context.Background(), methodACPRead, read, nil)
}

func (a *attnxAgent) handle(c attnxCommand) bool {
	switch c.Type {
	case "open":
		return a.open(c)
	case "configure":
		a.mu.Lock()
		a.setup = c.Setup
		a.emitSkills()
		a.mu.Unlock()
		a.tell(ACPRead{Method: AttnxConfigure, Text: a.runsOn(), Instructions: c.Setup.Instructions})
	case "submit":
		a.submit(c)
	case "compact":
		a.take(attnxMessage{Request: c.Request, Compacts: true}, ACPRead{Method: AttnxCompact})
	case "decide":
		a.mu.Lock()
		waits := a.asking[c.Call]
		delete(a.asking, c.Call)
		a.mu.Unlock()
		if waits == nil {
			a.emit("refused", map[string]any{"why": "nothing waits for a decision on " + c.Call})
			break
		}
		answer, _ := json.Marshal(map[string]string{"decision": c.Decision, "words": c.Words})
		a.tell(ACPRead{Method: AttnxDecide, Text: string(answer)})
		waits <- string(answer)
	case "askBeside":
		a.answersBeside(c.Request, c.Question)
	case "withdraw":
		a.mu.Lock()
		if at := slices.IndexFunc(a.kept.Queue, func(m attnxMessage) bool { return m.Request == c.Request }); at >= 0 {
			a.kept.Queue = slices.Delete(a.kept.Queue, at, at+1)
			a.became(c.Request, "unanswered")
			a.save()
		}
		a.say("submission", map[string]any{"request": c.Request, "status": a.kept.Taken[c.Request]})
		a.mu.Unlock()
		a.tell(ACPRead{Method: AttnxWithdraw})
	case "stop":
		a.mu.Lock()
		stopping := a.stopping
		a.stopping = nil
		cancelled := len(a.asking) > 0
		var drained bool
		a.kept.Queue = slices.DeleteFunc(a.kept.Queue, func(m attnxMessage) bool {
			if m.Request == "" {
				return false
			}
			a.became(m.Request, "unanswered")
			a.say("submission", map[string]any{"request": m.Request, "status": "unanswered", "reason": "aborted"})
			drained = true
			return true
		})
		if drained {
			a.save()
		}
		a.mu.Unlock()
		if cancelled {
			a.tell(ACPRead{Method: AttnxDecide, Text: AttnxCancelled})
		}
		if stopping != nil {
			close(stopping)
		}
		a.tell(ACPRead{Method: AttnxStop})
	}
	return true
}

func (a *attnxAgent) open(c attnxCommand) bool {
	a.mu.Lock()
	lost, opened := map[string]any{"after": c.After}, map[string]any{"protocol": 1, "models": attnxOffers(attnxServed())}
	holds := false
	if _, err := os.Stat(filepath.Join(programDir(), "attnx-older")); err == nil {
		a.older = true
		holds = a.enter(attnxFirst) && c.After <= a.kept.Last && (c.Talk <= attnxFirst || a.ended(c.After))
	} else {
		a.older = false
		lost["conversation"] = max(c.Talk, attnxFirst)
		holds = a.enter(max(c.Talk, attnxFirst)) && c.After <= a.kept.Last && (!c.Fork || a.fork(c.After))
		opened["conversation"] = a.kept.Conversation
	}
	if !holds {
		a.say("lost", lost)
		fifo, err := os.ReadFile(a.refusesOnce())
		if err == nil {
			<-attnxOpened(string(fifo))
		}
		a.say("refused", map[string]any{"why": fmt.Sprintf("the session does not hold position %d", c.After)})
		a.mu.Unlock()
		if err == nil {
			a.tell(ACPRead{Method: AttnxRefused})
		}
		return false
	}
	a.setup = c.Setup
	a.say("opened", opened)
	a.emitSkills()
	for _, it := range a.kept.Items {
		if it.At > c.After {
			a.say("item", map[string]any{"id": it.ID, "item": it.Item})
		}
	}
	if a.kept.Last > c.After {
		a.say("position", map[string]any{"after": a.kept.Last})
	}
	goesOn := a.kept.Working
	if goesOn {
		a.say("answer", map[string]any{"answer": a.kept.Last + 1, "texts": 0})
		a.say("status", map[string]any{"working": true})
		if !a.kept.Compacts {
			a.say("status", map[string]any{"working": true, "retry": map[string]any{"at": 0, "error": "The process ended while the model answered."}})
		}
	}
	a.say("status", map[string]any{"working": goesOn})
	a.say("background", map[string]any{"calls": a.background()})
	if goesOn {
		a.stopping = make(chan struct{})
		go a.work(a.stopping)
	}
	for _, call := range a.background() {
		a.hears(call, "interrupted", "")
	}
	a.mu.Unlock()
	read := ACPRead{Method: AttnxOpen, PID: os.Getpid(), Text: a.runsOn(), Env: os.Environ(), Instructions: c.Setup.Instructions, Session: filepath.Base(a.path)}
	for name, s := range attnxServers() {
		read.Servers = append(read.Servers, ACPServer{Name: name, URL: s.url, Authorization: s.authorization})
	}
	a.tell(read)
	return true
}

// attnxFirst is the conversation that every session starts with.
const attnxFirst = 1

// enter goes on in another conversation of the file, and says whether the file holds it. The work of the one before stops.
func (a *attnxAgent) enter(conversation int64) bool {
	if conversation == a.kept.Conversation {
		return true
	}
	next, holds := a.kept.Others[conversation]
	if holds {
		a.leaveFor(conversation, next)
	}
	return holds
}

func (a *attnxAgent) leaveFor(conversation int64, next attnxSession) {
	for _, call := range a.background() {
		a.hearsStopped(call)
	}
	left := a.kept
	others := left.Others
	if others == nil {
		others = map[int64]attnxSession{}
	}
	left.Others, left.Queue, left.Background, left.Working = nil, nil, nil, false
	others[left.Conversation] = left
	delete(others, conversation)
	next.Conversation, next.Others, next.Last = conversation, others, left.Last
	a.kept = next
	a.save()
}

// ended says whether a run of the conversation ended at that position.
func (a *attnxAgent) ended(at int64) bool {
	return slices.ContainsFunc(a.kept.Items, func(it attnxItem) bool { return it.At == at && it.Item["kind"] == "end" })
}

// fork goes on in a new conversation that holds what this one held up to a position. It hears of each command that ran in
// the background there.
func (a *attnxAgent) fork(at int64) bool {
	if !a.ended(at) {
		return false
	}
	held := slices.DeleteFunc(slices.Clone(a.kept.Items), func(it attnxItem) bool { return it.At > at })
	stopped := slices.DeleteFunc(a.background(), func(call string) bool {
		return !slices.ContainsFunc(held, func(it attnxItem) bool { return it.ID == call })
	})
	a.kept.Last++
	a.leaveFor(a.kept.Last, attnxSession{Items: held, Taken: map[string]string{}})
	for _, call := range stopped {
		a.hearsStopped(call)
	}
	a.save()
	return true
}

func (a *attnxAgent) hearsStopped(call string) {
	a.kept.Last++
	told := attnxMessage{Ended: call, End: attnxAborted}.told(a.kept.Last)
	told.At = a.kept.Last
	a.kept.Items = append(a.kept.Items, told)
}

func (a *attnxAgent) users() []string {
	var said []string
	for _, it := range a.kept.Items {
		if it.Item["kind"] == "user" {
			said = append(said, fmt.Sprint(it.Item["text"]))
		}
	}
	return said
}

func (a *attnxAgent) recalls() string {
	a.mu.Lock()
	defer a.mu.Unlock()
	said := a.users()
	return "I know: " + strings.Join(said[:len(said)-1], ", ")
}

// AttnxBesideTokens is what an answer beside the conversation uses. No run counts it.
const AttnxBesideTokens = 100

// answersBeside says what the conversation holds and keeps nothing of it. After the words "silent" it fails as attnx
// 5c311e9 does when its model only calls tools.
func (a *attnxAgent) answersBeside(request, question string) {
	a.tell(ACPRead{Method: AttnxBeside, Text: question})
	a.mu.Lock()
	defer a.mu.Unlock()
	said := a.users()
	usage := map[string]any{"input": 0, "output": AttnxBesideTokens, "cacheRead": 0, "cacheWrite": 0, "reasoning": 0}
	if said[len(said)-1] == "silent" {
		a.say("beside", map[string]any{"request": request, "status": "failed", "why": "The model gave no answer in words.", "usage": usage})
		return
	}
	a.say("beside", map[string]any{"request": request, "status": "answered", "text": "The user said " + strings.Join(said, ", "), "usage": usage})
}

// refusesOnce is the file that names the fifo of a lose.
func (a *attnxAgent) refusesOnce() string { return a.path + ".refuses-once" }

func attnxServers() map[string]httpMCPServer {
	var named map[string]struct {
		URL     string            `json:"url"`
		Headers map[string]string `json:"headers"`
	}
	_ = json.Unmarshal([]byte(os.Getenv("ATTNX_MCP_SERVERS")), &named)
	servers := map[string]httpMCPServer{}
	for name, s := range named {
		servers[name] = httpMCPServer{url: s.URL, authorization: s.Headers["Authorization"]}
	}
	return servers
}

func (a *attnxAgent) runsOn() string {
	a.mu.Lock()
	defer a.mu.Unlock()
	model := a.model()
	return "on " + model.provider + "/" + model.id + " at " + cmp.Or(a.setup.Effort, "default")
}

func (a *attnxAgent) model() attnxModel {
	if m := a.setup.Model; m != nil {
		return attnxModel{provider: m.Provider, id: m.Model}
	}
	return attnxServed()[0]
}

func (a *attnxAgent) emit(kind string, fields map[string]any) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.say(kind, fields)
}

func (a *attnxAgent) say(kind string, fields map[string]any) {
	fields["type"] = kind
	_ = a.out.Encode(fields)
}

func (a *attnxAgent) emitSkills() {
	if a.older {
		return
	}
	skills := attnxSkills()
	if a.sentSkills && slices.Equal(a.lastSkills, skills) {
		return
	}
	a.sentSkills = true
	a.lastSkills = slices.Clone(skills)
	a.say("skills", map[string]any{"skills": skills})
}

// commit stores items in one step, which has the next position, and then says them.
func (a *attnxAgent) commit(items ...attnxItem) {
	a.kept.Last++
	for _, it := range items {
		it.At = a.kept.Last
		a.kept.Items = append(slices.DeleteFunc(a.kept.Items, func(was attnxItem) bool { return was.ID == it.ID }), it)
	}
	a.save()
	for _, it := range items {
		a.say("item", map[string]any{"id": it.ID, "item": it.Item})
		if a.unplaced && it.Item["kind"] == "end" {
			os.Exit(1)
		}
	}
	if !a.unplaced {
		a.say("position", map[string]any{"after": a.kept.Last})
	}
}

func (a *attnxAgent) save() {
	kept, err := json.Marshal(a.kept)
	if err == nil {
		err = os.WriteFile(a.path+".new", kept, 0o600)
	}
	if err == nil {
		err = os.Rename(a.path+".new", a.path)
	}
	if err != nil {
		fmt.Fprintf(os.Stderr, "attnx: store the session: %v\n", err)
		os.Exit(1)
	}
}

func (a *attnxAgent) submit(c attnxCommand) {
	m := attnxMessage{Request: c.Request, Steers: c.Mode == "steer"}
	for _, part := range c.Content {
		if part.Type == "image" {
			m.Images = append(m.Images, part.Data)
			continue
		}
		m.Text += part.Text
	}
	a.take(m, ACPRead{Method: AttnxPrompt, Text: m.Text, Images: m.Images})
}

func (a *attnxAgent) take(m attnxMessage, read ACPRead) {
	a.mu.Lock()
	if status, taken := a.kept.Taken[m.Request]; taken {
		a.say("submission", map[string]any{"request": m.Request, "status": status})
		a.mu.Unlock()
		return
	}
	if m.Text == "drop" && !a.kept.Died {
		a.kept.Died = true
		a.save()
		os.Exit(1)
	}
	if left := a.left; left != nil {
		a.left = nil
		a.hears(left.call, "done", left.script)
	}
	a.kept.Queue = append(a.kept.Queue, m)
	a.became(m.Request, "queued")
	if a.kept.Working {
		if m.Steers {
			read.Method = AttnxSteer
		}
		a.save()
		a.say("submission", map[string]any{"request": m.Request, "status": "queued"})
	} else {
		a.kept.Working, a.stopping = true, make(chan struct{})
		a.place(a.next())
		a.say("status", map[string]any{"working": true})
		defer func() { go a.work(a.stopping) }()
	}
	a.mu.Unlock()
	a.tell(read)
}

func (a *attnxAgent) background() []string { return append([]string{}, a.kept.Background...) }

// hears tells the model that call, which went on in the background, has ended.
func (a *attnxAgent) hears(call, end, script string) {
	if !slices.Contains(a.kept.Background, call) {
		return
	}
	a.kept.Background = slices.DeleteFunc(a.kept.Background, func(id string) bool { return id == call })
	a.kept.Queue = append(a.kept.Queue, attnxMessage{Ended: call, End: end, Text: script, Steers: true})
	if a.kept.Working {
		a.save()
	} else {
		a.kept.Working, a.stopping = true, make(chan struct{})
		a.place(a.next())
		a.say("status", map[string]any{"working": true})
		go a.work(a.stopping)
	}
	a.say("background", map[string]any{"calls": a.background()})
}

func (m attnxMessage) told(entry int64) attnxItem {
	return attnxItem{ID: strconv.FormatInt(entry, 10), Item: map[string]any{"kind": "background", "call": m.Ended, "end": m.End, "text": "The command has ended."}}
}

func (a *attnxAgent) became(request, status string) { a.kept.Taken[request] = status }

// next takes the message whose turn it is: the first steer, or else the first message.
func (a *attnxAgent) next() attnxMessage {
	at := max(0, slices.IndexFunc(a.kept.Queue, func(m attnxMessage) bool { return m.Steers }))
	m := a.kept.Queue[at]
	a.kept.Queue = slices.Delete(a.kept.Queue, at, at+1)
	return m
}

func (a *attnxAgent) place(m attnxMessage) {
	a.kept.Words, a.kept.Compacts = m.Text, m.Compacts
	entry := a.kept.Last + 1
	if m.Ended != "" {
		a.kept.Words = cmp.Or(m.Text, "heard "+m.End)
		a.commit(m.told(entry))
		return
	}
	a.became(m.Request, "placed")
	a.say("submission", map[string]any{"request": m.Request, "status": "placed", "entry": entry})
	if m.Compacts {
		a.commit()
		return
	}
	a.commit(attnxItem{ID: strconv.FormatInt(entry, 10), Item: map[string]any{"kind": "user", "request": m.Request, "text": m.Text, "images": len(m.Images)}})
}

func (a *attnxAgent) work(stopping chan struct{}) {
	for {
		a.mu.Lock()
		words, compacts := a.kept.Words, a.kept.Compacts
		a.mu.Unlock()
		var end string
		if compacts {
			end = a.compacts("manual", stopping)
		} else {
			end = a.answer(words, stopping)
		}
		a.mu.Lock()
		var ended []attnxMessage
		if attnxStops(end) {
			a.kept.Queue = slices.DeleteFunc(a.kept.Queue, func(m attnxMessage) bool {
				if m.Ended != "" {
					ended = append(ended, m)
				}
				return m.Ended != ""
			})
		}
		if end == attnxAborted {
			for _, m := range a.kept.Queue {
				a.became(m.Request, "unanswered")
				a.say("submission", map[string]any{"request": m.Request, "status": "unanswered", "reason": "aborted"})
			}
			a.kept.Queue = nil
		}
		if attnxStops(end) || len(a.kept.Queue) == 0 {
			a.end(end, ended...)
			a.mu.Unlock()
			return
		}
		m := a.next()
		if !m.Steers {
			a.commitEnd(end)
		}
		a.place(m)
		a.mu.Unlock()
	}
}

const (
	attnxAnswered  = "answered"
	attnxAborted   = "aborted"
	attnxFailed    = "modelError"
	attnxSignedOut = "signedOut"
	attnxCompacted = "compacted"
	attnxTooShort  = "nothingToCompact"
)

// attnxStops says whether what waits when a run ends so gets no run of its own.
func attnxStops(end string) bool {
	return end == attnxAborted || end == attnxFailed || end == attnxSignedOut
}

// end ends the run and starts none for the commands that ended in it unheard.
func (a *attnxAgent) end(how string, unheard ...attnxMessage) {
	a.kept.Working, a.kept.Words, a.stopping = false, "", nil
	a.commitEnd(how)
	for _, m := range unheard {
		a.commit(m.told(a.kept.Last + 1))
	}
	a.say("status", map[string]any{"working": false})
}

func (a *attnxAgent) commitEnd(how string) {
	context := map[string]any{"input": 10, "output": 5, "cacheRead": 0, "cacheWrite": 0, "reasoning": 0}
	usage := context
	if a.long {
		a.long, usage = false, map[string]any{"input": 200_000, "output": 1_000, "cacheRead": 100_000, "cacheWrite": 4_000, "reasoning": 0}
	}
	item := map[string]any{"kind": "end", "end": how, "rounds": 0, "milliseconds": 8, "usage": usage, "context": context}
	switch how {
	case attnxFailed:
		item["detail"] = "The model failed."
		if a.failure != nil {
			item["failure"] = a.failure
			a.failure = nil
		}
	case attnxSignedOut:
		item["detail"] = "The provider does not know who asks."
		if a.model().key() == FakeAttnxRefusedKey {
			item["failure"] = map[string]any{"kind": "keyRefused"}
		}
	case attnxCompacted:
		item["context"] = map[string]any{"input": AttnxCompacted}
	case attnxTooShort:
		item["detail"], item["context"] = AttnxTooShort, map[string]any{}
	}
	a.commit(attnxItem{ID: strconv.FormatInt(a.kept.Last+1, 10), Item: item})
	a.emitSkills()
}

// speaks answers with text, which the model has said whole.
func (a *attnxAgent) speaks(text string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	answer := a.kept.Last + 1
	a.modelCalled(attnxAnswered)
	a.commit(attnxItem{ID: fmt.Sprintf("%d.0", answer), Item: map[string]any{"kind": "text", "text": text}})
	a.say("answer", map[string]any{"answer": answer, "texts": 1})
}

func (a *attnxAgent) modelCalled(end string) {
	model := a.model()
	event := map[string]any{"event": "modelCalled", "conversation": 1, "provider": model.provider, "model": model.id, "attempt": 1, "end": end, "milliseconds": 5, "firstPieceMilliseconds": nil, "usage": map[string]any{"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "reasoning": 0}}
	if end == attnxAnswered {
		event["firstPieceMilliseconds"], event["usage"] = 4, map[string]any{"input": 10, "output": 5, "cacheRead": 3, "cacheWrite": 2, "reasoning": 0}
	}
	switch model.provider {
	case "opencode-go":
		event["payer"], event["cost"], event["listCost"] = "go", 0, 0.023
	case "opencode":
		event["payer"], event["cost"] = "balance", 0.016
	}
	a.say("event", map[string]any{"event": event})
}

// compacts says how a compaction for reason went, and returns the end of a run that was for nothing else.
func (a *attnxAgent) compacts(reason string, stopping chan struct{}) string {
	a.mu.Lock()
	id := strconv.FormatInt(a.kept.Last+1, 10)
	a.say("item", map[string]any{"id": id, "item": map[string]any{"kind": "compaction", "reason": reason}})
	if a.kept.Cuts {
		a.kept.Cuts = false
		a.save()
		os.Exit(1)
	}
	hasAnswers := slices.ContainsFunc(a.kept.Items, func(it attnxItem) bool { return it.Item["kind"] == "text" })
	a.mu.Unlock()
	how := attnxCompacted
	item := map[string]any{"kind": "compaction", "reason": reason, "end": attnxCompacted, "before": AttnxFull, "after": AttnxCompacted}
	if gate := acpCompactGatePath(); gate != "" {
		select {
		case <-stopping:
			how, item = attnxAborted, map[string]any{"kind": "compaction", "reason": reason, "end": attnxAborted}
		case <-attnxOpened(gate):
		}
	}
	if how == attnxCompacted && !hasAnswers {
		how, item = attnxTooShort, map[string]any{"kind": "compaction", "reason": reason, "end": "failed", "why": AttnxTooShort}
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	a.commit(attnxItem{ID: id, Item: item})
	return how
}

type attnxCall struct {
	id   string
	item map[string]any
}

// calls answers with a line, when there is one, and a call of tool.
func (a *attnxAgent) calls(line, tool string, arguments map[string]any) attnxCall {
	a.mu.Lock()
	defer a.mu.Unlock()
	answer := a.kept.Last + 1
	var items []attnxItem
	if line != "" {
		items = append(items, attnxItem{ID: fmt.Sprintf("%d.0", answer), Item: map[string]any{"kind": "text", "text": line}})
	}
	call := attnxCall{id: fmt.Sprintf("%d/call0", answer), item: map[string]any{"kind": "call", "tool": tool, "arguments": arguments, "status": "pending", "text": "", "images": 0}}
	a.modelCalled(attnxAnswered)
	a.commit(append(items, attnxItem{ID: call.id, Item: call.item})...)
	return call
}

func (a *attnxAgent) shows(call attnxCall, status string) {
	call.item["status"] = status
	a.say("item", map[string]any{"id": call.id, "item": call.item})
}

func (a *attnxAgent) returns(call attnxCall, end, text string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	call.item["status"], call.item["end"], call.item["text"] = "done", end, text
	a.commit(attnxItem{ID: call.id, Item: call.item})
}

func attnxOpened(fifo string) chan struct{} {
	opened := make(chan struct{})
	go func() {
		if f, err := os.Open(fifo); err == nil {
			f.Close()
		}
		close(opened)
	}()
	return opened
}

// answer runs the script of words, and says how the run ends when no message waits.
func (a *attnxAgent) answer(words string, stopping chan struct{}) string {
	a.mu.Lock()
	answers := a.model().answers()
	a.mu.Unlock()
	command, arg, _ := strings.Cut(words, " ")
	if !answers && command != "fail" {
		return attnxSignedOut
	}
	switch command {
	case "limit", "notOffered", "noCredit", "unavailable":
		a.mu.Lock()
		a.failure = map[string]any{"kind": command}
		if reset, err := strconv.ParseInt(arg, 10, 64); err == nil {
			a.failure["resetsAt"] = reset
		}
		a.mu.Unlock()
		return attnxFailed
	case "fail":
		select {
		case <-stopping:
			return attnxAborted
		case <-attnxOpened(arg):
			if !answers {
				return attnxSignedOut
			}
			a.mu.Lock()
			a.modelCalled("failed")
			a.mu.Unlock()
			return attnxFailed
		}
	case "gate":
		call := a.calls("before the gate", "bash", map[string]any{"command": "wait " + arg})
		a.mu.Lock()
		a.shows(call, "running")
		a.mu.Unlock()
		select {
		case <-stopping:
			a.returns(call, "aborted", "")
			return attnxAborted
		case <-attnxOpened(arg):
		}
		a.returns(call, "done", "opened")
		a.mu.Lock()
		steered := slices.ContainsFunc(a.kept.Queue, func(m attnxMessage) bool { return m.Steers })
		a.mu.Unlock()
		if !steered {
			a.speaks("after the gate")
		}
	case "leave":
		fifo, script, _ := strings.Cut(arg, " ")
		call := a.calls("", "bash", map[string]any{"command": "wait " + fifo, "background": true})
		a.returns(call, "done", "The command runs in the background.")
		a.mu.Lock()
		a.kept.Background = append(a.kept.Background, call.id)
		a.save()
		a.say("background", map[string]any{"calls": a.background()})
		a.mu.Unlock()
		a.speaks("it runs in the background")
		if fifo == "next" {
			a.mu.Lock()
			a.left = &attnxLeft{call.id, script}
			a.mu.Unlock()
			break
		}
		go func() {
			<-attnxOpened(fifo)
			a.mu.Lock()
			defer a.mu.Unlock()
			a.hears(call.id, "done", script)
		}()
	case "halt":
		call := a.calls("", "stop", map[string]any{"number": 7})
		end, _, stopped := a.permitted(call, stopping)
		if stopped {
			a.returns(call, end, "")
			return attnxAborted
		}
		a.mu.Lock()
		a.kept.Background = nil
		a.save()
		a.say("background", map[string]any{"calls": a.background()})
		a.mu.Unlock()
		a.returns(call, end, "7 was stopped.")
		a.speaks("nothing runs any more")
	case "heard":
		a.speaks("the command ended: " + arg)
	case "call":
		n, _ := strconv.Atoi(arg)
		for i := range n {
			a.returns(a.calls("", "read", map[string]any{"path": "f" + strconv.Itoa(i)}), "done", "words")
		}
		a.speaks("made " + arg + " calls")
	case "ask":
		call := a.calls("", "bash", map[string]any{"command": arg})
		end, text, stopped := a.permitted(call, stopping)
		a.returns(call, end, text)
		if stopped {
			return attnxAborted
		}
		a.speaks("the call was " + end)
	case "program":
		program := a.calls("", "codemode", map[string]any{"code": "await tools.bash({command: " + strconv.Quote(arg) + "})"})
		end, text, stopped := a.permitted(program, stopping)
		if end == "done" {
			call := attnxCall{id: program.id + "/0", item: map[string]any{"kind": "call", "by": program.id, "tool": "bash", "arguments": map[string]any{"command": arg}, "text": "", "images": 0}}
			end, text, stopped = a.permitted(call, stopping)
			a.returns(call, end, text)
		}
		if end == "refused" {
			end = "failed"
		}
		a.returns(program, end, text)
		if stopped {
			return attnxAborted
		}
		a.speaks("the program was " + end)
	case "die":
		a.mu.Lock()
		died := a.kept.Died
		if !died {
			a.kept.Died = true
			a.save()
			a.say("item", map[string]any{"id": fmt.Sprintf("%d.0", a.kept.Last+1), "item": map[string]any{"kind": "text", "text": "words that nothing stored"}})
			os.Exit(1)
		}
		a.mu.Unlock()
		a.speaks("went on")
	case "full":
		if a.compacts("threshold", stopping) == attnxAborted {
			return attnxAborted
		}
		a.speaks("went on")
	case "cut":
		a.mu.Lock()
		a.kept.Cuts = true
		a.mu.Unlock()
		a.speaks("the next compaction is cut off")
	case "unplaced":
		a.mu.Lock()
		a.unplaced = true
		a.mu.Unlock()
		a.speaks("said once")
	case "problems":
		for _, tool := range []string{"read.file", "read_file"} {
			a.emit("problem", map[string]any{"server": "docs", "why": "its tool " + tool + " has a name that cannot be used"})
		}
		a.speaks("answered with neither tool")
	case "repeat":
		a.mu.Lock()
		died := a.kept.Died
		a.kept.Died = true
		first := fmt.Sprintf("%d.0", a.kept.Last+1)
		a.mu.Unlock()
		if died {
			a.speaks("went on")
			break
		}
		a.speaks("first")
		a.speaks("second")
		a.emit("item", map[string]any{"id": first, "item": map[string]any{"kind": "text", "text": "first"}})
		<-stopping
		return attnxAborted
	case "lose":
		a.mu.Lock()
		if arg != "" {
			_ = os.WriteFile(a.refusesOnce(), []byte(arg), 0o600)
		}
		_ = os.Remove(a.path)
		os.Exit(1)
	case "record":
		result, err := callMCPTool(attnxServers()["attn"], "attn_record", map[string]any{"script": arg}, nil)
		if err != nil {
			result.Text = "attn_record failed: " + err.Error()
		}
		a.speaks(result.Text)
	case "model":
		a.speaks(a.runsOn())
	case "recall":
		a.speaks(a.recalls())
	case "long":
		a.mu.Lock()
		a.long = true
		a.mu.Unlock()
		a.speaks("done, after many calls")
	case "say":
		text, err := strconv.Unquote(arg)
		if err != nil {
			text = err.Error()
		}
		a.speaks(text)
	case "noted":
		a.mu.Lock()
		a.kept.Noted = arg
		a.mu.Unlock()
		a.speaks("noted")
	default:
		a.mu.Lock()
		noted := a.kept.Noted
		a.mu.Unlock()
		if noted != "" {
			return a.answer(noted, stopping)
		}
		a.speaks("you said: " + words)
	}
	return attnxAnswered
}

func (a *attnxAgent) permitted(call attnxCall, stopping chan struct{}) (end, text string, stopped bool) {
	a.mu.Lock()
	if slices.Contains(a.setup.FreeTools, "*") || slices.Contains(a.setup.FreeTools, call.item["tool"].(string)) {
		a.shows(call, "running")
		a.mu.Unlock()
		return "done", "ran", false
	}
	answered := make(chan string, 1)
	a.asking[call.id] = answered
	a.shows(call, "asking")
	a.mu.Unlock()
	select {
	case <-stopping:
		a.mu.Lock()
		delete(a.asking, call.id)
		a.mu.Unlock()
		return "aborted", "", true
	case raw := <-answered:
		var got struct{ Decision, Words string }
		_ = json.Unmarshal([]byte(raw), &got)
		if got.Decision == "allow" {
			return "done", "ran", false
		}
		return "refused", got.Words, false
	}
}
