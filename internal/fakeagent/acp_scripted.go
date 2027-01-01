package fakeagent

import (
	"bufio"
	"bytes"
	"cmp"
	"context"
	_ "embed"
	"encoding/json"
	"fmt"
	"maps"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"
)

// CodexACPAgentName is the fake codex-acp: the scripted ACP agent, answering initialize and session/new with the lines the ACP spike recorded from codex-acp 2.13.0, and RecordedPrompt with the failed turn it
// recorded, signed out. No other Codex turn was recorded, so other prompts get the scripted answers. A model switch gets the
// efforts codex-acp offered on that model in its sweep (journals/codex-acp.efforts.json); a switch to one of the three
// listed models the sweep never reached is refused. Its sessions run the MCP servers of CODEX_CONFIG beside the session
// call's, whose approvals it drops, as codex-acp 2.13.0's createSessionConfig and prepareMcpServer do.
const CodexACPAgentName = "codex-acp"

// OpenCode is the chat harness the fake opencode answers for.
const OpenCode = Harness("opencode")

// OpenCodeACPAgentName is the fake opencode: the scripted ACP agent, answering initialize and session/new with the
// lines of journals/opencode.journal, attn's journal of OpenCode 2.4.5 with no sign-in. Prompts get the scripted answers,
// except that a rejected ask ends the turn as OpenCode 2.4.5 ended it in the probes on seed s-dp5v3n: askInTurn.
const OpenCodeACPAgentName = "opencode"

// PiACPAgentName is the fake pi-acp: the scripted ACP agent, answering initialize and session/new with the lines of
// journals/pi.journal, pi-acp 0.0.36 running pi 1.3.0 signed in to OpenAI, which offers pi's models and thinking levels.
// Signed out, it refuses session/new with Authentication required, as it starts. The startup notice pi-acp sends
// after its answer to session/new reaches attn after attn's first prompt, the latest attn can read it. RecordedPrompt
// gets the turn pi ended with OpenAI's refusal of openai/gpt-5.5 on a ChatGPT sign-in, other prompts the scripted answers, and a model switch the thinking levels pi offered on that model in its sweep
// (journals/pi-acp.efforts.json).
const PiACPAgentName = "pi-acp"

// codexACPJournal is the spike's Codex journals cut to the exchanges attn sends, with the agent's session id written
// as @session@.
//
//go:embed codex-acp.journal
var codexACPJournal []byte

const recordedSession = "@session@"

// RecordedPrompt is the prompt a fake that stands for a real agent answers with the turn its journal recorded.
const RecordedPrompt = "recorded"

// ScriptedACPAgentName is the fake harness command of the chat harnesses: an ACP agent that answers each prompt by
// its words, so a test steers a turn from the composer.
//
//	gate <fifo>      streams a line and starts a call, then holds the turn until a writer opens fifo, which ends
//	                 both, or attn cancels it
//	deaf <fifo>      as gate, in a turn that leaves each steer to attn, as an agent whose turn is ending does
//	waking <fifo>    as gate, but it says nothing until it has left one steer to attn, as OpenCode 2.4.5 does with a
//	                 steer that comes before its run starts
//	mute <fifo>      as gate, in a turn that leaves each steer to attn, but says so only once it has ended
//	chatty <fifo>    as gate, in a turn that says a line after each steer it takes, as pi does when it streams on
//	belated <fifo>   as gate, in a turn that takes each steer, but says so only once it has ended
//	stubborn         says that it goes on, and never ends the turn, not when attn cancels it either
//	call <n>         makes n calls that each end at once
//	warn <fifo>      answers, leaving a call running, and once a writer opens fifo sends ACPModelWarning with no run
//	                 open, as codex-acp does after session/load, then ends the call
//	own <fifo> <fifo>
//	                 answers, and once a writer opens the first fifo starts a call with no prompt open, as an agent
//	                 that works by itself does. It ends the call and says so once a writer opens the second
//	subagent <fifo>  starts a call of a background subagent and holds the turn until attn cancels it. Once it has
//	                 answered the cancel, it waits for a writer to open fifo, then sends words of the stopped work and
//	                 the end of the subagent's call, as claude-agent-acp does after a stop
//	ask [command]    asks attn's permission to run command, rm -rf build when none is named, in a call of its own, and
//	                 answers with the option attn chose; ask other <title> asks the same about a call of kind other
//	ask-later <command>
//	                 answers, and then asks attn's permission to run command with no run open, as a background subagent
//	                 of OpenCode 2.4.5 does
//	asks <a>; <b>    asks for each command at once, each in a call of its own, and answers with the options attn
//	                 chose, in order
//	run <command>    runs command in a shell, in the agent's own environment and folder, and answers with what it
//	                 printed
//	presence         calls attn's presence tool with the MCP server its session call named, and answers with its result
//	record <script>  calls attn's attn_record tool with script, as presence does, and answers with its result
//	edit <path>      writes path with an edit call
//	pr <url>         opens the pull request at url with an execute call
//	background       starts a call that returns with a command left running, as Claude's backgrounded Bash does
//	forget [model]   answers, and from then on every scripted agent refuses to resume or load its session, as after
//	                 a home move to a machine without the agent's own transcript. Each session they open instead first
//	                 names model, when one is given, in a config_option_update, as agy's recording has it
//	lose             answers, having dropped all that came before from its session, so that no place there is known any more
//	model            answers "on <model> at <effort>", the config options it runs the turn on
//	context <used> <size>
//	                 answers with a usage_update of used tokens of a size-token window
//	compact <before> <after> [fifo]
//	                 compacts as OpenCode 2.4.5 does: a usage_update of before tokens, compaction_update in_progress,
//	                 compaction_summary_chunks, and once a writer opens fifo, when one is named, compaction_update
//	                 completed with the summary; then a usage_update of after tokens, unless after is "-", and an
//	                 answer to the prompt with no usage. after "failed" or "cancelled" ends the compaction so, failed
//	                 with ACPCompactionError
//	idle-compact <fifo> <fifo>
//	                 answers, and once a writer opens the first fifo, with no run open, starts a compaction that
//	                 completes once a writer opens the second
//	goes-over <model>
//	                 runs model from then on though nobody asked it to, and says so in two config_option_updates, as
//	                 agy's recording has it
//	say <words>      answers words, a quoted Go string
//	count <words>    answers words, a quoted Go string, and from then on each usage_update names no cost, as those of
//	                 codex-acp 2.13.0 and 2.17.0 do (live chats on 2026-12-27)
//	noted <script>   answers, and from then on runs script for each prompt that is no script, such as what attn itself
//	                 writes, as an agent that keeps an instruction about them does
//	anything else    answers "you said: <words>"
//
// Each turn but a compaction's ends as Claude's do: a usage_update names ACPModel and the conversation's cost so far,
// ACPTurnCost more than the turn before, and the answer to the prompt carries ACPTurnTokens.
//
// Its sessions offer the models FakeACPModels and the efforts FakeACPEfforts as config options, and start on the
// first of each, the stand-ins claude-agent-acp 0.115.1 lists: a model "Default (recommended)" whose description
// names the model it runs, FakeACPDefaultRuns, and an effort "Default" that names none.
// It tells the kit of each session call it reads before it acts on it, and tells it ACPStopped when attn stops it.
const ScriptedACPAgentName = "claude-agent-acp"

// ACPModelWarning is what the warn script says with no run open, as codex-acp warns after session/load that the
// session was recorded with another model.
const ACPModelWarning = "this session was recorded with another model"

// ACPCompactionError is the error of a compaction the compact script fails.
const ACPCompactionError = "the summary did not fit"

const (
	ACPModel      = "claude-fake"
	ACPTurnCost   = 0.01
	ACPTurnTokens = 15
)

// ACPStopped is the read the fake ACP agent reports when its input closes or it is told to terminate.
const ACPStopped = "stopped"

// ACPOwnWorkEnded is the read the fake ACP agent reports once the own script has written its last words.
const ACPOwnWorkEnded = "own-work/ended"

// ACPModelsAsked is the method of the ACPRead a session/new makes that attn sends only to read which models the agent
// offers. It opens in a scratch folder of attn's, and no chat does.
const ACPModelsAsked = "session/new for its models"

// ACPModelTried is the method of the ACPRead a set_config_option makes in such a session, where attn switches from model
// to model to read the efforts of each.
const ACPModelTried = "session/set_config_option for its models"

const acpProbeFolder = "attn-acp-probe-"

func (p acpSessionParams) asksForModels() bool {
	return strings.HasPrefix(filepath.Base(p.Cwd), acpProbeFolder)
}

// ACPPermission is the method of the ACPRead each answer to the agent's session/request_permission makes; its Text is
// the answer's result.
const ACPPermission = "session/request_permission"

// ACPModeSet is the method of the ACPRead each switch of the agent's mode makes; its Text is the agent's word for it.
const ACPModeSet = "session/set_config_option mode"

const methodACPRead = "acp_read"

// FakeACPModels and FakeACPEfforts are the values of the scripted ACP agent's model and effort config options.
var (
	FakeACPModels  = []string{"default", "haiku", "opus"}
	FakeACPEfforts = []string{"default", "low", "medium", "high"}
	fakeACPModes   = []string{"agent", "workspace-write"}
)

const FakeACPDefaultRuns = "opus"

// ACPRead is a call a scripted ACP agent read: initialize, whose Text is its clientCapabilities and whose Env is the
// environment the agent started with, session/new, resume, load, prompt, cancel, or set_config_option, whose Text is
// "<config id>=<value>". A session call carries its MCP servers, the instructions of its system prompt, and the
// session session/new made or resume and load take back. A session/prompt also carries each block's text in Blocks.
type ACPRead struct {
	PID          int         `json:"pid,omitempty"`
	Method       string      `json:"method"`
	Text         string      `json:"text,omitempty"`
	Env          []string    `json:"env,omitempty"`
	Blocks       []string    `json:"blocks,omitempty"`
	Images       []string    `json:"images,omitempty"`
	Servers      []ACPServer `json:"servers,omitempty"`
	Instructions string      `json:"instructions,omitempty"`
	Session      string      `json:"session,omitempty"`
	// Remembers is what the session of a session/prompt holds from before it, each "user: " or "assistant: " and the words.
	Remembers []string `json:"remembers,omitempty"`
}

const (
	acpCompactGate    = "acp-compact-gate"
	acpSessionNewGate = "acp-session-new-gate"
	acpNoResume       = "acp-no-resume"
)

func acpGatePath(name string) string {
	path := filepath.Join(programDir(), name)
	if _, err := os.Stat(path); err == nil {
		return path
	}
	return ""
}

func waitACPGate(name string) {
	if gate := acpGatePath(name); gate != "" {
		if f, err := os.Open(gate); err == nil {
			f.Close()
		}
	}
}

func acpCompactGatePath() string { return acpGatePath(acpCompactGate) }

func waitACPCompactGate() { waitACPGate(acpCompactGate) }

// ACPServer is an MCP server an agent's session runs: one its session call named, one attn's Pi extension registers, or
// one of the agent's own config, CODEX_CONFIG or OPENCODE_CONFIG_CONTENT. Only CODEX_CONFIG can carry Approved, the tools
// Codex runs without asking, and only OPENCODE_CONFIG_CONTENT Direct, a server whose tools stay out of Code Mode.
type ACPServer struct {
	Type          string `json:"type,omitempty"`
	Name          string `json:"name"`
	URL           string `json:"url,omitempty"`
	Authorization string `json:"authorization,omitempty"`
	Command       string `json:"command,omitempty"`

	Approved []string `json:"approved,omitempty"`
	Direct   bool     `json:"direct,omitempty"`
}

var openCodeEnvReference = regexp.MustCompile(`\{env:([^}]+)\}`)

func openCodeConfigServers() []ACPServer {
	var config struct {
		MCP struct {
			Servers map[string]struct {
				URL      string            `json:"url"`
				Headers  map[string]string `json:"headers"`
				CodeMode *bool             `json:"codemode"`
			} `json:"servers"`
		} `json:"mcp"`
	}
	raw := openCodeEnvReference.ReplaceAllStringFunc(os.Getenv("OPENCODE_CONFIG_CONTENT"), func(reference string) string {
		return os.Getenv(openCodeEnvReference.FindStringSubmatch(reference)[1])
	})
	if json.Unmarshal([]byte(raw), &config) != nil {
		return nil
	}
	var servers []ACPServer
	for _, name := range slices.Sorted(maps.Keys(config.MCP.Servers)) {
		s := config.MCP.Servers[name]
		direct := s.CodeMode != nil && !*s.CodeMode
		servers = append(servers, ACPServer{Type: "http", Name: name, URL: s.URL, Authorization: s.Headers["Authorization"], Direct: direct})
	}
	return servers
}

func codexConfigServers() []ACPServer {
	var config map[string]any
	if json.Unmarshal([]byte(os.Getenv("CODEX_CONFIG")), &config) != nil {
		return nil
	}
	byName := map[string]*ACPServer{}
	for _, key := range slices.Sorted(maps.Keys(config)) {
		path, ok := strings.CutPrefix(key, "mcp_servers.")
		if !ok {
			continue
		}
		name, setting, _ := strings.Cut(path, ".")
		if byName[name] == nil {
			byName[name] = &ACPServer{Type: "http", Name: name}
		}
		value, _ := config[key].(string)
		tool, approval := strings.CutSuffix(strings.TrimPrefix(setting, "tools."), ".approval_mode")
		switch {
		case setting == "url":
			byName[name].URL = value
		case setting == "bearer_token_env_var":
			byName[name].Authorization = "Bearer " + os.Getenv(value)
		case approval && value == "approve":
			byName[name].Approved = append(byName[name].Approved, tool)
		}
	}
	servers := make([]ACPServer, 0, len(byName))
	for _, name := range slices.Sorted(maps.Keys(byName)) {
		servers = append(servers, *byName[name])
	}
	return servers
}

// piExtensionHost loads the extension named by -e and runs its handlers as pi 1.3.0 does: a -e extension before the
// user's, one of which here fixes the prompt text by adding to it, and built-in MCP last, which lists the servers in
// options.sections.mcp_servers. It fails when the extension refuses the run or leaves its credential in the environment,
// and prints the servers and the appended system prompt. The order and shapes are from pi's dist/core/extensions/runner.js,
// dist/core/package-manager.js and dist/extensions/mcp/index.js.
//
//go:embed pi_extension_host.mjs
var piExtensionHost string

func runPi() int {
	at := slices.Index(os.Args, "-e")
	if at < 0 || at+1 == len(os.Args) {
		fmt.Fprintf(os.Stderr, "fake pi: started with %q, want an extension\n", os.Args)
		return 2
	}
	node := exec.Command("node", "--input-type=module", "-e", piExtensionHost, os.Args[at+1])
	node.Stdout, node.Stderr = os.Stdout, os.Stderr
	if err := node.Run(); err != nil {
		fmt.Fprintf(os.Stderr, "fake pi: %v\n", err)
		return 1
	}
	return 0
}

// piSession is what a session of pi-acp 0.0.36 runs: PI_ACP_PI_COMMAND, or pi, with pi-acp's own environment. pi-acp
// drops the servers a session call names.
func piSession() ([]ACPServer, string) {
	command := os.Getenv("PI_ACP_PI_COMMAND")
	if command == "" {
		return nil, ""
	}
	pi := exec.Command(command, "--mode", "rpc", "--no-themes")
	pi.Stderr = os.Stderr
	out, err := pi.Output()
	var started struct {
		Servers      []ACPServer `json:"servers"`
		Instructions string      `json:"instructions"`
	}
	if err == nil {
		err = json.Unmarshal(out, &started)
	}
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake pi-acp: %s: %v\n", command, err)
		os.Exit(1)
	}
	for i := range started.Servers {
		started.Servers[i].Type = "http"
	}
	return started.Servers, started.Instructions
}

type acpSessionParams struct {
	SessionID  string `json:"sessionId"`
	Cwd        string `json:"cwd"`
	MCPServers []struct {
		Type    string `json:"type"`
		Name    string `json:"name"`
		URL     string `json:"url"`
		Command string `json:"command"`
		Headers []struct {
			Name  string `json:"name"`
			Value string `json:"value"`
		} `json:"headers"`
	} `json:"mcpServers"`
	SystemPrompt *struct {
		Mode    string `json:"mode"`
		Content []struct {
			Text string `json:"text"`
		} `json:"content"`
	} `json:"systemPrompt"`
	Meta struct {
		Antigravity struct {
			SystemPrompt struct {
				Append string `json:"append"`
			} `json:"systemPrompt"`
		} `json:"antigravity"`
	} `json:"_meta"`
}

func (p acpSessionParams) read(method string) ACPRead {
	read := ACPRead{Method: method}
	if p.asksForModels() {
		read.Method = ACPModelsAsked
	}
	for _, s := range p.MCPServers {
		server := ACPServer{Type: s.Type, Name: s.Name, URL: s.URL, Command: s.Command}
		for _, h := range s.Headers {
			if h.Name == "Authorization" {
				server.Authorization = h.Value
			}
		}
		read.Servers = append(read.Servers, server)
	}
	if p.SystemPrompt != nil && p.SystemPrompt.Mode == "append" {
		for _, block := range p.SystemPrompt.Content {
			read.Instructions += block.Text
		}
	}
	read.Instructions += p.Meta.Antigravity.SystemPrompt.Append
	return read
}

type scriptedACP struct {
	name     string
	out      *json.Encoder
	outMu    sync.Mutex
	control  *rpcPeer
	pending  map[string]chan json.RawMessage
	cancel   chan struct{}
	nextID   int
	servers  []ACPServer
	mu       sync.Mutex
	recorded map[string]acpExchange
	model    string
	effort   string
	mode     string
	turns    int
	// working is the id of the prompt whose turn runs.
	working string
	// deaf: the turn that runs takes no steer.
	deaf bool
	// refused: gets the steers left to attn by a turn that says nothing until it has left one.
	refused chan struct{}
	// chatty: the turn that runs says a line after each steer it takes.
	chatty bool
	// afterwards: the outcome with which the turn that runs answers its steers, which unanswered holds, once it has
	// ended; "" answers each at once.
	afterwards string
	unanswered []json.RawMessage
	startup    [][]byte
	efforts    sweep
	// saidQuota is the quota that the client knows.
	saidQuota json.RawMessage
	// noted is the script for the prompts that are none.
	noted string
	// rewinds: attn declared that it takes cursors and cuts a session at them.
	rewinds bool
	// unplaced: the session was resumed without its history, so its next prompt gets no cursor.
	unplaced bool
	// costless leaves the cost out of each usage_update.
	costless bool
	// probed: attn opened the session only to read which models the agent offers.
	probed bool
}

type acpLine struct {
	ID     json.RawMessage `json:"id,omitempty"`
	Method string          `json:"method,omitempty"`
	Params json.RawMessage `json:"params,omitempty"`
	Result json.RawMessage `json:"result,omitempty"`
}

func runScriptedACP(name string) int {
	switch {
	case name == ScriptedACPAgentName && slices.Equal(os.Args[1:], ACPLogin):
		return signInToACP(name)
	case name == ScriptedACPAgentName && slices.Equal(os.Args[1:], ACPLogout):
		return signOutOfACP(name)
	case name == OpenCodeACPAgentName && len(os.Args) > 1 && os.Args[1] == "auth":
		fmt.Println("opencode auth " + strings.Join(os.Args[2:], " "))
		return 0
	case name == OpenCodeACPAgentName && len(os.Args) > 1 && os.Args[1] == "api":
		return runOpenCodeAPI(os.Args[2:])
	case name == OpenCodeACPAgentName && len(os.Args) > 1 && (os.Args[1] == "serve" || os.Args[1] == "--server"):
		return runOpenCode(os.Args[1:])
	}
	recorded := map[string]acpExchange{}
	if journal, ok := handshakeJournal(name); ok {
		script, err := parseACPJournal(name, journal)
		if err != nil {
			fmt.Fprintf(os.Stderr, "%s: %v\n", name, err)
			return 1
		}
		for _, ex := range script {
			recorded[ex.expect.Method] = ex
		}
	}
	efforts := sweepOf(name)
	if len(recorded) == 0 {
		efforts = nil
	}
	cfg, err := loadConfig(programDir())
	if err != nil {
		fmt.Fprintf(os.Stderr, "%s: %v\n", ScriptedACPAgentName, err)
		return 1
	}
	control, err := dialControl(cfg, nil)
	if err != nil {
		fmt.Fprintf(os.Stderr, "%s: %v\n", ScriptedACPAgentName, err)
		return 1
	}
	a := &scriptedACP{name: name, out: json.NewEncoder(os.Stdout), control: control.start(), pending: map[string]chan json.RawMessage{}, cancel: make(chan struct{}, 1), recorded: recorded, efforts: efforts, model: FakeACPModels[0], effort: FakeACPEfforts[0], mode: fakeACPModes[0]}
	for _, o := range a.recordedOptions() {
		option, _ := o.(map[string]any)
		runs, _ := option["currentValue"].(string)
		switch option["category"] {
		case "model":
			a.model = runs
		case "thought_level":
			a.effort = runs
		case "mode":
			a.mode = runs
		}
	}
	stop := sync.OnceFunc(func() {
		a.tell(ACPRead{Method: ACPStopped})
		os.Exit(0)
	})
	terms := make(chan os.Signal, 1)
	signal.Notify(terms, syscall.SIGTERM)
	go func() {
		<-terms
		stop()
	}()
	reader := bufio.NewReaderSize(os.Stdin, 1<<20)
	for {
		raw, err := reader.ReadBytes('\n')
		if len(raw) == 0 && err != nil {
			stop()
		}
		var l acpLine
		if json.Unmarshal(raw, &l) != nil {
			continue
		}
		a.handle(l)
	}
}

// handshakeJournal is the journal a scripted agent that stands for a real one answers from, with the agent's session
// id written as @session@.
func handshakeJournal(name string) ([]byte, bool) {
	switch name {
	case CodexACPAgentName:
		return codexACPJournal, true
	case OpenCodeACPAgentName:
		journal, err := recordedJournals.ReadFile("journals/opencode.journal")
		return journal, err == nil
	case PiACPAgentName:
		journal, err := recordedJournals.ReadFile("journals/pi.journal")
		return journal, err == nil
	}
	return nil, false
}

func (a *scriptedACP) tell(read ACPRead) {
	read.PID = os.Getpid()
	_ = a.control.call(context.Background(), methodACPRead, read, nil)
}

func (a *scriptedACP) send(v any) {
	a.outMu.Lock()
	defer a.outMu.Unlock()
	_ = a.out.Encode(v)
}

func (a *scriptedACP) reply(id json.RawMessage, result any) {
	unanswered, outcome := a.settled(id)
	a.send(map[string]any{"jsonrpc": "2.0", "id": id, "result": result})
	for _, steer := range unanswered {
		a.send(map[string]any{"jsonrpc": "2.0", "id": steer, "result": map[string]any{"outcome": outcome}})
	}
}

// settled ends the turn of the prompt id names, so a steer from then on finds none, and returns the steers it left
// unanswered with the outcome to answer them.
func (a *scriptedACP) settled(id json.RawMessage) (unanswered []json.RawMessage, outcome string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.working != string(id) {
		return nil, ""
	}
	unanswered, outcome = a.unanswered, a.afterwards
	a.working, a.deaf, a.refused, a.chatty, a.afterwards, a.unanswered = "", false, nil, false, "", nil
	return unanswered, outcome
}

// replay answers request id with the lines the agent wrote after the recorded request, in session.
func (a *scriptedACP) replay(id json.RawMessage, ex acpExchange, session string) {
	a.outMu.Lock()
	defer a.outMu.Unlock()
	for _, line := range ex.reply {
		line = withRequestID(bytes.ReplaceAll(line, []byte(recordedSession), []byte(session)), ex.expect.ID, id)
		_, _ = os.Stdout.Write(append(line, '\n'))
	}
}

// codexUsed holds the pools of the stand-in's account as codex-acp 2.17.0 answers quota/status, once a test wrote them.
const codexUsed = "codex-used.json"

func (a *scriptedACP) quota() json.RawMessage {
	pools, err := os.ReadFile(filepath.Join(programDir(), codexUsed))
	if a.name != CodexACPAgentName || err != nil {
		return nil
	}
	return pools
}

// tellQuota says the whole quota again when it is another one than the client knows.
func (a *scriptedACP) tellQuota() {
	if now := a.quota(); now != nil && !bytes.Equal(now, a.saidQuota) {
		a.saidQuota = now
		a.send(map[string]any{"jsonrpc": "2.0", "method": "quota/status_update", "params": now})
	}
}

// withCapability is a recorded answer to initialize whose agent also has that capability.
func (ex acpExchange) withCapability(name string) acpExchange {
	with := acpExchange{expect: ex.expect}
	for _, line := range ex.reply {
		with.reply = append(with.reply, bytes.Replace(line, []byte(`"agentCapabilities":{`), []byte(`"agentCapabilities":{"`+name+`":{},`), 1))
	}
	return with
}

// opened answers session/new with the lines the agent wrote after the recorded request, except its agent messages,
// which it holds for sendStartup: pi-acp sends pi's startup notice as one right after its answer, and attn may read it
// only once it has sent its first prompt.
func (a *scriptedACP) opened(id json.RawMessage, ex acpExchange, session string) {
	answer := acpExchange{expect: ex.expect}
	for _, line := range ex.reply {
		if !bytes.Contains(line, []byte(`"sessionUpdate":"agent_message_chunk"`)) {
			answer.reply = append(answer.reply, a.withOptions(line))
			continue
		}
		a.mu.Lock()
		a.startup = append(a.startup, bytes.ReplaceAll(line, []byte(recordedSession), []byte(session)))
		a.mu.Unlock()
	}
	a.replay(id, answer, session)
}

// withOptions is a recorded line with the config options it answers as the agent has them now.
func (a *scriptedACP) withOptions(line json.RawMessage) json.RawMessage {
	var answer map[string]any
	if json.Unmarshal(line, &answer) != nil {
		return line
	}
	result, _ := answer["result"].(map[string]any)
	if result["configOptions"] == nil {
		return line
	}
	result["configOptions"] = a.configOptions()
	now, err := json.Marshal(answer)
	if err != nil {
		panic(err)
	}
	return now
}

// sendStartup sends the agent messages opened held, ahead of the first prompt's answer.
func (a *scriptedACP) sendStartup() {
	a.mu.Lock()
	startup := a.startup
	a.startup = nil
	a.mu.Unlock()
	a.outMu.Lock()
	defer a.outMu.Unlock()
	for _, line := range startup {
		_, _ = os.Stdout.Write(append(line, '\n'))
	}
}

func (a *scriptedACP) update(session string, update map[string]any) {
	a.send(map[string]any{"jsonrpc": "2.0", "method": "session/update", "params": map[string]any{"sessionId": session, "update": update}})
}

func sessionCostPath(session string) string {
	return filepath.Join(programDir(), "acp-session-cost-"+filepath.Base(session))
}

// closeUsage sends the usage_update that closes a turn: the session's cost so far, as ACP defines it, also after a
// resume by another process, ACPTurnCost more than the turn before, with meta as its _meta.
func (a *scriptedACP) closeUsage(session string, meta map[string]any, used, size int64) {
	a.mu.Lock()
	spent := ACPTurnCost
	if data, err := os.ReadFile(sessionCostPath(session)); err == nil {
		before, _ := strconv.ParseFloat(string(data), 64)
		spent += before
	}
	_ = os.WriteFile(sessionCostPath(session), []byte(strconv.FormatFloat(spent, 'g', -1, 64)), 0o600)
	a.mu.Unlock()
	usage := map[string]any{"sessionUpdate": "usage_update", "used": used, "size": size, "cost": map[string]any{"amount": spent, "currency": "USD"}}
	if a.costless {
		delete(usage, "cost")
	}
	if meta != nil {
		usage["_meta"] = meta
	}
	a.update(session, usage)
}

func (a *scriptedACP) say(session, text string) {
	said := a.hear(session, "assistant", text)
	chunk := map[string]any{"sessionUpdate": "agent_message_chunk", "content": map[string]any{"type": "text", "text": text}}
	if a.name == OpenCodeACPAgentName {
		chunk["messageId"] = said.ID
	}
	a.update(session, chunk)
}

func (a *scriptedACP) handle(l acpLine) {
	switch {
	case l.Method == "" && l.ID != nil:
		a.mu.Lock()
		answer := a.pending[string(l.ID)]
		delete(a.pending, string(l.ID))
		a.mu.Unlock()
		a.tell(ACPRead{Method: ACPPermission, Text: string(l.Result)})
		if answer != nil {
			answer <- l.Result
		}
	case l.Method == "initialize":
		var p struct {
			ClientCapabilities json.RawMessage `json:"clientCapabilities"`
		}
		_ = json.Unmarshal(l.Params, &p)
		var can struct {
			Session struct {
				Cursors *struct{} `json:"cursors"`
				Rewind  *struct{} `json:"rewind"`
			} `json:"session"`
		}
		_ = json.Unmarshal(p.ClientCapabilities, &can)
		a.rewinds = can.Session.Cursors != nil && can.Session.Rewind != nil
		a.tell(ACPRead{Method: l.Method, Text: string(p.ClientCapabilities), Env: os.Environ()})
		resumes := acpGatePath(acpNoResume) == ""
		if ex, ok := a.recorded[l.Method]; ok && resumes {
			if a.quota() != nil {
				ex = ex.withCapability("quota")
			}
			a.replay(l.ID, ex, "")
			return
		}
		sessions := map[string]any{"systemPrompt": map[string]any{}}
		if resumes {
			sessions["resume"] = map[string]any{}
		}
		result := map[string]any{"protocolVersion": 1, "agentCapabilities": map[string]any{"loadSession": resumes, "promptCapabilities": map[string]any{"image": true}, "mcpCapabilities": map[string]any{"http": true}, "sessionCapabilities": sessions}, "authMethods": authMethods(l.Params)}
		a.reply(l.ID, result)
	case l.Method == "quota/status" && a.quota() != nil:
		a.saidQuota = a.quota()
		a.reply(l.ID, a.saidQuota)
	case l.Method == "session/new":
		session := "fake-" + strconv.Itoa(os.Getpid())
		keepSession(a.name, session)
		a.session(l, session)
		var asked acpSessionParams
		_ = json.Unmarshal(l.Params, &asked)
		a.probed = asked.asksForModels()
		if !a.probed {
			waitACPGate(acpSessionNewGate)
		}
		a.namesModelBeforeItOpens(session)
		ex, recorded := a.recorded[l.Method]
		switch {
		case recorded && signedOut(a.name) && ex.refused():
			a.replay(l.ID, ex, session)
			return
		case recorded && signedOut(a.name):
			a.send(map[string]any{"jsonrpc": "2.0", "id": l.ID, "error": map[string]any{"code": -32000, "message": "Authentication required"}})
			return
		case recorded && !ex.refused():
			a.opened(l.ID, ex, session)
			if a.name == ScriptedACPAgentName {
				a.send(map[string]any{"jsonrpc": "2.0", "method": "auth/status_update", "params": authStatus(a.name)})
			}
			return
		}
		a.reply(l.ID, map[string]any{"sessionId": session, "configOptions": a.configOptions()})
		a.send(map[string]any{"jsonrpc": "2.0", "method": "auth/status_update", "params": authStatus(a.name)})
	case l.Method == "session/resume" || l.Method == "session/load":
		if resumed := a.session(l, ""); forgotten(resumed) {
			a.send(map[string]any{"jsonrpc": "2.0", "id": l.ID, "error": map[string]any{"code": -32002, "message": "Resource not found: " + resumed}})
			return
		}
		a.unplaced = l.Method == "session/resume"
		a.reply(l.ID, map[string]any{"configOptions": a.configOptions()})
	case l.Method == "session/rewind" && a.name == CodexACPAgentName && a.rewinds:
		a.rewind(l)
	case l.Method == "session/set_config_option":
		a.setConfigOption(l)
	case l.Method == "session/cancel":
		a.tell(ACPRead{Method: l.Method})
		select {
		case a.cancel <- struct{}{}:
		default:
		}
	case l.Method == "_session/steering":
		a.steer(l)
	case l.Method == "session/prompt":
		read, session, last := l.prompt()
		read.Remembers = a.remembers(session)
		select {
		case <-a.cancel:
		default:
		}
		a.tell(read)
		a.sendStartup()
		a.begins(session, last)
		a.mu.Lock()
		a.working = string(l.ID)
		a.steersAs(last)
		a.mu.Unlock()
		go a.turn(l.ID, session, last)
	case l.ID != nil:
		a.send(map[string]any{"jsonrpc": "2.0", "id": l.ID, "error": map[string]any{"code": -32601, "message": "no " + l.Method}})
	}
}

// steersAs sets how the turn that words begin answers its steers, before the agent can read one.
func (a *scriptedACP) steersAs(words string) {
	command, _, _ := strings.Cut(words, " ")
	a.chatty = command == "chatty"
	a.deaf = command == "deaf" || command == "waking"
	a.afterwards = map[string]string{"mute": "promptRequired", "belated": "injected"}[command]
	if command == "waking" {
		a.refused = make(chan struct{}, 1)
	}
}

// prompt is the read of a call that carries a prompt, the session it is for, and the last words of the prompt.
func (l acpLine) prompt() (read ACPRead, session, last string) {
	var p struct {
		SessionID string `json:"sessionId"`
		Prompt    []struct {
			Type string `json:"type"`
			Text string `json:"text"`
			Data string `json:"data"`
		} `json:"prompt"`
	}
	_ = json.Unmarshal(l.Params, &p)
	read.Method = l.Method
	for _, block := range p.Prompt {
		if block.Type == "image" {
			read.Images = append(read.Images, block.Data)
			continue
		}
		read.Blocks, last = append(read.Blocks, block.Text), block.Text
	}
	read.Text = strings.Join(read.Blocks, "")
	return read, p.SessionID, last
}

// steer adds a prompt to the turn that runs, or leaves it to attn when none does, as codex-acp 2.13.0, OpenCode 2.4.5
// and pi-acp 0.0.36 do for idleBehavior promptRequired.
func (a *scriptedACP) steer(l acpLine) {
	read, session, _ := l.prompt()
	a.mu.Lock()
	chatty := a.chatty
	outcome := "injected"
	if a.working == "" || a.deaf {
		outcome = "promptRequired"
	}
	refused := a.refused
	waits := a.afterwards != ""
	if waits {
		a.unanswered = append(a.unanswered, l.ID)
	}
	a.mu.Unlock()
	if !waits {
		a.reply(l.ID, map[string]any{"outcome": outcome})
	}
	select {
	case refused <- struct{}{}:
	default:
	}
	if chatty {
		a.say(session, "still at the gate")
	}
	a.tell(read)
}

// session tells the kit of a session call, naming the session it made or takes back, keeps its MCP servers, and
// returns that session.
func (a *scriptedACP) session(l acpLine, made string) string {
	var p acpSessionParams
	_ = json.Unmarshal(l.Params, &p)
	read := p.read(l.Method)
	read.Session = cmp.Or(made, p.SessionID)
	if a.name == CodexACPAgentName {
		read.Servers = append(codexConfigServers(), read.Servers...)
	}
	if a.name == OpenCodeACPAgentName {
		read.Servers = append(openCodeConfigServers(), read.Servers...)
	}
	if a.name == PiACPAgentName {
		read.Servers, read.Instructions = piSession()
	}
	a.mu.Lock()
	a.servers = read.Servers
	a.mu.Unlock()
	a.tell(read)
	return read.Session
}

func (a *scriptedACP) record(script string) string {
	a.mu.Lock()
	servers := a.servers
	a.mu.Unlock()
	for _, s := range servers {
		if s.Name != "attn" || s.Type != "http" {
			continue
		}
		result, err := callMCPTool(httpMCPServer{url: s.URL, authorization: s.Authorization}, "attn_record", map[string]any{"script": script}, nil)
		if err != nil {
			return "attn_record failed: " + err.Error()
		}
		return result.Text
	}
	return "no attn server"
}

func forgottenPath() string { return filepath.Join(programDir(), "forgotten-acp-sessions") }

func opensNamingPath() string { return filepath.Join(programDir(), "acp-opens-naming") }

func (a *scriptedACP) namesModelBeforeItOpens(session string) {
	model, _ := os.ReadFile(opensNamingPath())
	if len(model) == 0 {
		return
	}
	a.mu.Lock()
	runs := a.model
	a.mu.Unlock()
	a.namesModel(session, string(model))
	a.mu.Lock()
	a.model = runs
	a.mu.Unlock()
}

// namesModel has the agent run model, and say so though nobody asked it to.
func (a *scriptedACP) namesModel(session, model string) {
	a.mu.Lock()
	a.model = model
	a.mu.Unlock()
	a.update(session, map[string]any{"sessionUpdate": "config_option_update", "configOptions": a.configOptions()})
}

func forget(session string) {
	f, err := os.OpenFile(forgottenPath(), os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		return
	}
	defer f.Close()
	fmt.Fprintln(f, session)
}

func forgotten(session string) bool {
	data, _ := os.ReadFile(forgottenPath())
	for _, line := range strings.Split(string(data), "\n") {
		if line == session {
			return true
		}
	}
	return false
}

func (a *scriptedACP) turn(id json.RawMessage, session, words string) {
	used, size := int64(100), int64(1000)
	ended := func(reason string) {
		a.closeUsage(session, map[string]any{"_claude/origin": map[string]any{"kind": "human"}, "_claude/model": ACPModel}, used, size)
		a.tellQuota()
		a.reply(id, map[string]any{"stopReason": reason, "usage": map[string]any{"inputTokens": 10, "outputTokens": ACPTurnTokens - 10, "totalTokens": ACPTurnTokens}})
	}
	command, arg, _ := strings.Cut(words, " ")
	if a.compacts(words) {
		a.compactCommand(id, session)
		return
	}
	a.mu.Lock()
	a.turns++
	a.mu.Unlock()
	if ex, ok := a.recorded["session/prompt"]; ok && words == RecordedPrompt {
		a.settled(id)
		a.replay(id, ex, session)
		return
	}
	switch command {
	case "gate", "deaf", "mute", "belated", "chatty", "waking":
		a.mu.Lock()
		refused := a.refused
		a.mu.Unlock()
		if refused != nil {
			select {
			case <-refused:
			case <-a.cancel:
				ended("cancelled")
				return
			}
		}
		if command == "waking" {
			a.mu.Lock()
			a.deaf = false
			a.mu.Unlock()
		}
		call := "gate-" + strconv.FormatInt(time.Now().UnixNano(), 36)
		a.say(session, "before the gate")
		a.update(session, map[string]any{"sessionUpdate": "tool_call", "toolCallId": call, "title": "wait at the gate", "kind": "execute", "status": "in_progress", "rawInput": map[string]any{"command": "wait " + arg}})
		opened := make(chan struct{})
		go func() {
			if f, err := os.Open(arg); err == nil {
				f.Close()
			}
			close(opened)
		}()
		select {
		case <-a.cancel:
			ended("cancelled")
			return
		case <-opened:
		}
		a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "completed", "content": []any{map[string]any{"type": "content", "content": map[string]any{"type": "text", "text": "opened"}}}})
		a.say(session, "after the gate")
		ended("end_turn")
	case "say", "count":
		a.costless = a.costless || command == "count"
		text, err := strconv.Unquote(arg)
		if err != nil {
			text = err.Error()
		}
		a.say(session, text)
		ended("end_turn")
	case "noted":
		a.noted = arg
		a.say(session, "noted")
		ended("end_turn")
	case "background":
		a.update(session, map[string]any{"sessionUpdate": "tool_call", "toolCallId": "background", "title": "run the dev server", "kind": "execute", "status": "in_progress", "rawInput": map[string]any{"command": "serve", "run_in_background": true}})
		a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": "background", "_meta": map[string]any{"claudeCode": map[string]any{"toolName": "Bash", "toolResponse": map[string]any{"backgroundTaskId": "task-1"}}}})
		a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": "background", "status": "completed"})
		a.say(session, "the server runs in the background")
		ended("end_turn")
	case "stubborn":
		a.say(session, "i go on")
		select {}
	case "refuse":
		a.say(session, "i will not")
		ended("refusal")
	case "lose":
		writeSession(acpSessionPath(a.name, session), nil)
		a.say(session, "lost")
		ended("end_turn")
	case "forget":
		forget(session)
		_ = os.WriteFile(opensNamingPath(), []byte(arg), 0o600)
		a.say(session, "forgotten")
		ended("end_turn")
	case "subagent":
		a.say(session, "starting a subagent")
		a.update(session, map[string]any{"sessionUpdate": "tool_call", "toolCallId": "subagent-read", "title": "read a file", "kind": "read", "status": "in_progress", "rawInput": map[string]any{"path": "notes.md"}})
		<-a.cancel
		ended("cancelled")
		if f, err := os.Open(arg); err == nil {
			f.Close()
		}
		a.say(session, "words of the stopped work")
		a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": "subagent-read", "status": "failed"})
	case "warn":
		a.update(session, map[string]any{"sessionUpdate": "tool_call", "toolCallId": "warn-wait", "title": "wait in the background", "kind": "execute", "status": "in_progress", "rawInput": map[string]any{"command": "wait " + arg}})
		ended("end_turn")
		if f, err := os.Open(arg); err == nil {
			f.Close()
		}
		a.say(session, ACPModelWarning)
		a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": "warn-wait", "status": "completed"})
	case "own":
		var start, end string
		fmt.Sscan(arg, &start, &end)
		a.say(session, "you said: "+words)
		ended("end_turn")
		if f, err := os.Open(start); err == nil {
			f.Close()
		}
		own := map[string]any{"sessionUpdate": "tool_call", "toolCallId": "own-work", "title": "work", "kind": "execute", "status": "in_progress", "rawInput": map[string]any{"command": "work"}}
		a.update(session, own)
		if f, err := os.Open(end); err == nil {
			f.Close()
		}
		a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": "own-work", "status": "completed"})
		a.say(session, "my work ended")
		a.tell(ACPRead{Method: ACPOwnWorkEnded})
	case "call":
		n, _ := strconv.Atoi(arg)
		for i := range n {
			call := "call-" + strconv.Itoa(i) + "-" + strconv.FormatInt(time.Now().UnixNano(), 36)
			a.update(session, map[string]any{"sessionUpdate": "tool_call", "toolCallId": call, "title": "read a file", "kind": "read", "status": "in_progress", "rawInput": map[string]any{"path": "f" + strconv.Itoa(i)}})
			a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "completed"})
		}
		a.say(session, "made "+arg+" calls")
		ended("end_turn")
	case "edit":
		a.update(session, map[string]any{"sessionUpdate": "tool_call", "toolCallId": "edit", "title": "Write " + arg, "kind": "edit", "status": "pending", "rawInput": map[string]any{}})
		a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": "edit", "rawInput": map[string]any{"file_path": arg, "content": "# Plan\n"}, "locations": []any{map[string]any{"path": arg}}})
		a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": "edit", "status": "completed", "content": []any{map[string]any{"type": "diff", "path": arg, "oldText": nil, "newText": "# Plan\n"}}})
		a.say(session, "wrote "+arg)
		ended("end_turn")
	case "pr":
		a.update(session, map[string]any{"sessionUpdate": "tool_call", "toolCallId": "pr", "title": "Terminal", "kind": "execute", "status": "pending", "rawInput": map[string]any{}})
		a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": "pr", "rawInput": map[string]any{"command": "gh pr create --fill"}, "title": "gh pr create --fill"})
		a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": "pr", "status": "completed", "content": []any{map[string]any{"type": "content", "content": map[string]any{"type": "text", "text": "```console\n" + arg + "\n```"}}}})
		a.say(session, "opened "+arg)
		ended("end_turn")
	case "ask-later":
		ended("end_turn")
		<-a.askPermission(session, arg)
	case "ask", "asks":
		asked := []string{arg}
		if command == "asks" {
			asked = strings.Split(arg, ";")
		}
		if a.name == OpenCodeACPAgentName {
			if a.askInTurn(session, asked) {
				a.say(session, "allowed")
				ended("end_turn")
			} else {
				ended("cancelled")
			}
			return
		}
		answers := make([]chan json.RawMessage, len(asked))
		for i, one := range asked {
			answers[i] = a.askPermission(session, strings.TrimSpace(one))
		}
		chosen := make([]string, len(asked))
		for i, answer := range answers {
			var picked struct {
				Outcome struct {
					Outcome  string `json:"outcome"`
					OptionID string `json:"optionId"`
				} `json:"outcome"`
			}
			_ = json.Unmarshal(<-answer, &picked)
			if picked.Outcome.Outcome == "cancelled" {
				a.say(session, "cancelled")
				ended("cancelled")
				return
			}
			chosen[i] = picked.Outcome.OptionID
		}
		a.say(session, "allowed "+strings.Join(chosen, ", "))
		ended("end_turn")
	case "presence":
		a.say(session, a.record("return presence()"))
		ended("end_turn")
	case "record":
		a.say(session, a.record(arg))
		ended("end_turn")
	case "run":
		printed, err := exec.Command("/bin/sh", "-c", arg).CombinedOutput()
		text := strings.TrimSpace(string(printed))
		if err != nil {
			text += "\n" + err.Error()
		}
		a.say(session, text)
		ended("end_turn")
	case "context":
		fmt.Sscan(arg, &used, &size)
		a.say(session, "context "+arg)
		ended("end_turn")
	case "compact":
		var before int64
		var after, gate string
		fmt.Sscan(arg, &before, &after, &gate)
		a.update(session, map[string]any{"sessionUpdate": "usage_update", "used": before, "size": int64(1_000_000)})
		a.compact(session, after, gate)
		a.reply(id, map[string]any{"stopReason": "end_turn"})
	case "idle-compact":
		var start, end string
		fmt.Sscan(arg, &start, &end)
		a.say(session, "you said: "+words)
		ended("end_turn")
		if f, err := os.Open(start); err == nil {
			f.Close()
		}
		a.compact(session, "-", end)
	case "goes-over":
		a.namesModel(session, arg)
		a.namesModel(session, arg)
		a.say(session, "went over to "+arg)
		ended("end_turn")
	case "model":
		a.mu.Lock()
		model, effort := a.model, a.effort
		a.mu.Unlock()
		a.say(session, "on "+model+" at "+effort)
		ended("end_turn")
	default:
		if a.noted != "" {
			a.turn(id, session, a.noted)
			return
		}
		a.say(session, "you said: "+words)
		ended("end_turn")
	}
}

func (a *scriptedACP) compactCommand(id json.RawMessage, session string) {
	gate := acpCompactGatePath()
	switch a.name {
	case CodexACPAgentName:
		a.compact(session, "31000", gate)
		a.reply(id, map[string]any{"stopReason": "end_turn"})
	case PiACPAgentName:
		if gate != "" {
			if f, err := os.Open(gate); err == nil {
				f.Close()
			}
		}
		a.mu.Lock()
		turns := a.turns
		a.mu.Unlock()
		if turns == 0 {
			a.send(map[string]any{"jsonrpc": "2.0", "id": id, "error": map[string]any{"code": -32603, "message": "Internal error: pi compact failed: Nothing to compact (session too small)"}})
			return
		}
		a.update(session, map[string]any{"sessionUpdate": "agent_message_chunk", "content": map[string]any{"type": "text", "text": "Compaction completed.\nTokens before: 120000\nSummary of conversation."}})
		a.reply(id, map[string]any{"stopReason": "end_turn"})
	default:
		a.compact(session, "-", gate)
		a.reply(id, map[string]any{"stopReason": "end_turn"})
	}
}

func (a *scriptedACP) compact(session, after, gate string) {
	compaction := "compaction-" + strconv.FormatInt(time.Now().UnixNano(), 36)
	summary := []string{"## Objective\n", "- Not yet stated."}
	a.update(session, map[string]any{"sessionUpdate": "compaction_update", "compactionId": compaction, "status": "in_progress"})
	for _, chunk := range summary {
		a.update(session, map[string]any{"sessionUpdate": "compaction_summary_chunk", "compactionId": compaction, "content": map[string]any{"type": "text", "text": chunk}})
	}
	if gate != "" {
		if f, err := os.Open(gate); err == nil {
			f.Close()
		}
	}
	switch after {
	case "failed":
		a.update(session, map[string]any{"sessionUpdate": "compaction_update", "compactionId": compaction, "status": "failed", "error": ACPCompactionError})
		return
	case "cancelled":
		a.update(session, map[string]any{"sessionUpdate": "compaction_update", "compactionId": compaction, "status": "cancelled"})
		return
	}
	a.update(session, map[string]any{"sessionUpdate": "compaction_update", "compactionId": compaction, "status": "completed", "summary": []any{map[string]any{"type": "text", "text": strings.Join(summary, "")}}})
	if used, err := strconv.ParseInt(after, 10, 64); err == nil {
		a.update(session, map[string]any{"sessionUpdate": "usage_update", "used": used, "size": int64(1_000_000)})
	}
}

func (a *scriptedACP) configOptions() []any {
	a.mu.Lock()
	defer a.mu.Unlock()
	if recorded := a.recordedOptions(); recorded != nil {
		return recorded
	}
	named := func(v string) string { return strings.ToUpper(v[:1]) + v[1:] }
	option := func(id, category, current string, values []string, entry func(string) map[string]any) map[string]any {
		var options []any
		for _, v := range values {
			options = append(options, entry(v))
		}
		return map[string]any{"id": id, "name": id, "category": category, "type": "select", "currentValue": current, "options": options}
	}
	model := func(v string) map[string]any {
		entry := map[string]any{"value": v, "name": named(v) + " 5.5", "description": named(v) + " 5.5 · a scripted model"}
		if v == "default" {
			entry = map[string]any{"value": v, "name": "Default (recommended)", "description": named(FakeACPDefaultRuns)}
		}
		return entry
	}
	effort := func(v string) map[string]any { return map[string]any{"value": v, "name": named(v)} }
	return []any{option("model", "model", a.model, FakeACPModels, model), option("effort", "thought_level", a.effort, FakeACPEfforts, effort), option("mode", "mode", a.mode, fakeACPModes, effort)}
}

// recordedOptions are the config options the recorded session/new offered, each on the model or effort the agent
// runs where the option offers it, with the efforts the sweep's agent offered on that model.
func (a *scriptedACP) recordedOptions() []any {
	recorded := newSessionOptions(a.recorded["session/new"])
	if recorded == nil {
		return nil
	}
	return a.efforts.on(withConfiguredAgents(recorded), map[any]string{"model": a.model, "thought_level": a.effort, "mode": a.mode})
}

// withConfiguredAgents adds the agents OPENCODE_CONFIG_CONTENT defines to the mode option, as opencode v2.4.5 does.
func withConfiguredAgents(recorded []map[string]any) []map[string]any {
	var config struct {
		Agent map[string]json.RawMessage `json:"agent"`
	}
	if json.Unmarshal([]byte(os.Getenv("OPENCODE_CONFIG_CONTENT")), &config) != nil {
		return recorded
	}
	options := slices.Clone(recorded)
	for i, o := range options {
		if o["category"] != "mode" {
			continue
		}
		o = maps.Clone(o)
		values, _ := o["options"].([]any)
		values = slices.Clone(values)
		for name := range config.Agent {
			values = append(values, map[string]any{"value": name, "name": name})
		}
		o["options"], options[i] = values, o
	}
	return options
}

// recordedCategory is the category of the config option id the recorded session/new offered.
func (a *scriptedACP) recordedCategory(id string) any {
	for _, o := range a.recordedOptions() {
		if option, _ := o.(map[string]any); option["id"] == id {
			return option["category"]
		}
	}
	return nil
}

// recordedValues are the values the config option id offers now, which the recorded agent takes as the real one
// does.
func (a *scriptedACP) recordedValues(id string) []string {
	var values []string
	for _, o := range a.recordedOptions() {
		if option, _ := o.(map[string]any); option["id"] == id {
			entries, _ := option["options"].([]any)
			for _, e := range entries {
				entry, _ := e.(map[string]any)
				if v, ok := entry["value"].(string); ok {
					values = append(values, v)
				}
			}
		}
	}
	return values
}

func (a *scriptedACP) setConfigOption(l acpLine) {
	var p struct {
		ConfigID string `json:"configId"`
		Value    string `json:"value"`
	}
	_ = json.Unmarshal(l.Params, &p)
	switch {
	case a.probed:
		a.tell(ACPRead{Method: ACPModelTried, Text: p.ConfigID + "=" + p.Value})
	case p.ConfigID == "mode":
		a.tell(ACPRead{Method: ACPModeSet, Text: p.Value})
	default:
		a.tell(ACPRead{Method: "session/set_config_option", Text: p.ConfigID + "=" + p.Value})
	}
	a.mu.Lock()
	switch {
	case p.ConfigID == "mode" && (slices.Contains(fakeACPModes, p.Value) || slices.Contains(a.recordedValues("mode"), p.Value)):
		a.mode = p.Value
	case p.ConfigID == "model" && (slices.Contains(FakeACPModels, p.Value) || slices.Contains(a.recordedValues("model"), p.Value)) && a.swept(p.Value):
		a.model = p.Value
		if option := a.efforts[p.Value]; option != nil && !offersValue(option, a.effort) {
			a.effort, _ = option["currentValue"].(string)
		}
	case p.ConfigID == "effort" && slices.Contains(FakeACPEfforts, p.Value),
		a.recordedCategory(p.ConfigID) == "thought_level" && slices.Contains(a.recordedValues(p.ConfigID), p.Value):
		a.effort = p.Value
	default:
		a.mu.Unlock()
		a.send(map[string]any{"jsonrpc": "2.0", "id": l.ID, "error": map[string]any{"code": -32602, "message": "no value " + p.Value + " for " + p.ConfigID}})
		return
	}
	a.mu.Unlock()
	a.reply(l.ID, map[string]any{"configOptions": a.configOptions()})
}

// swept says the agent knows the efforts of model: a recorded agent knows those of each model its sweep reached.
func (a *scriptedACP) swept(model string) bool {
	_, ok := a.efforts[model]
	return a.efforts == nil || ok
}

// ACPLogin is the scripted agent's own sign-in, the args of the terminal auth method its initialize lists when the
// client runs logins in a terminal, as claude-agent-acp 0.115.1 lists "--cli auth login --claudeai".
var ACPLogin = []string{"--cli", "auth", "login", "--claudeai"}

// ACPLogout is the scripted agent's own sign-out, as claude-agent-acp 0.115.1 signs out with "--cli auth logout".
var ACPLogout = []string{"--cli", "auth", "logout"}

// ACPAccount is the account the scripted agent says it is signed in as.
const ACPAccount = "Claude subscription"

func signedOutPath(name string) string { return filepath.Join(programDir(), name+"-signed-out") }

func signedOut(name string) bool {
	_, err := os.Stat(signedOutPath(name))
	return err == nil
}

func signInToACP(name string) int {
	if err := os.Remove(signedOutPath(name)); err != nil && !os.IsNotExist(err) {
		fmt.Fprintf(os.Stderr, "%s: %v\n", name, err)
		return 1
	}
	fmt.Println("Login successful.")
	return 0
}

func signOutOfACP(name string) int {
	if err := os.WriteFile(signedOutPath(name), nil, 0o600); err != nil {
		fmt.Fprintf(os.Stderr, "%s: %v\n", name, err)
		return 1
	}
	fmt.Println("Successfully logged out from your Anthropic account.")
	return 0
}

func authMethods(params json.RawMessage) []any {
	var p struct {
		ClientCapabilities struct {
			Auth struct {
				Terminal bool `json:"terminal"`
			} `json:"auth"`
		} `json:"clientCapabilities"`
	}
	_ = json.Unmarshal(params, &p)
	if !p.ClientCapabilities.Auth.Terminal {
		return []any{}
	}
	return []any{map[string]any{"id": "claude-ai-login", "name": "Claude Subscription", "type": "terminal", "args": ACPLogin}}
}

// authStatus is who the agent says is signed in, which it says after its answer to session/new, as claude-agent-acp
// 0.115.1 can.
func authStatus(name string) map[string]any {
	if signedOut(name) {
		return map[string]any{"state": "unauthenticated"}
	}
	return map[string]any{"state": "authenticated", "accounts": []any{map[string]any{"label": ACPAccount, "active": true}}}
}

// askInTurn asks for each call as OpenCode does, the next once the one before it is answered, and reports whether every
// call was allowed. A reject fails every call of the turn at once, also the one it still asks about, and the turn ends
// only once that ask is answered too.
func (a *scriptedACP) askInTurn(session string, asked []string) bool {
	calls := make([]string, len(asked))
	for i, command := range asked {
		calls[i] = "shell-" + strconv.Itoa(i) + "-" + strconv.FormatInt(time.Now().UnixNano(), 36)
		a.update(session, map[string]any{"sessionUpdate": "tool_call", "toolCallId": calls[i], "name": "shell", "title": strings.TrimSpace(command), "kind": "execute", "status": "in_progress", "rawInput": map[string]any{"command": strings.TrimSpace(command)}})
	}
	for i, command := range asked {
		if a.allowedCall(<-a.askAbout(session, calls[i], strings.TrimSpace(command))) {
			continue
		}
		var next chan json.RawMessage
		if i+1 < len(asked) {
			next = a.askAbout(session, calls[i+1], strings.TrimSpace(asked[i+1]))
		}
		for j := i; j < len(calls); j++ {
			said := "Tool execution interrupted"
			if j == i {
				said = "The user declined this tool call"
			}
			a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": calls[j], "status": "failed", "content": []any{map[string]any{"type": "content", "content": map[string]any{"type": "text", "text": said}}}})
		}
		if next != nil {
			<-next
		}
		return false
	}
	for _, call := range calls {
		a.update(session, map[string]any{"sessionUpdate": "tool_call_update", "toolCallId": call, "status": "completed"})
	}
	return true
}

func (a *scriptedACP) allowedCall(answer json.RawMessage) bool {
	var picked struct {
		Outcome struct {
			OptionID string `json:"optionId"`
		} `json:"outcome"`
	}
	_ = json.Unmarshal(answer, &picked)
	return picked.Outcome.OptionID == "once" || picked.Outcome.OptionID == "always"
}

func (a *scriptedACP) askAbout(session, call, command string) chan json.RawMessage {
	a.mu.Lock()
	a.nextID++
	ask := json.RawMessage(strconv.Itoa(a.nextID))
	answer := make(chan json.RawMessage, 1)
	a.pending[string(ask)] = answer
	a.mu.Unlock()
	a.send(map[string]any{"jsonrpc": "2.0", "id": ask, "method": "session/request_permission", "params": map[string]any{"sessionId": session, "toolCall": map[string]any{"toolCallId": call, "name": "shell", "title": command, "kind": "execute", "status": "pending", "rawInput": map[string]any{"command": command}}, "options": []any{
		map[string]any{"optionId": "once", "name": "Allow once", "kind": "allow_once"},
		map[string]any{"optionId": "always", "name": "Always allow", "kind": "allow_always"},
		map[string]any{"optionId": "reject", "name": "Reject", "kind": "reject_once"},
	}}})
	return answer
}

func (a *scriptedACP) askPermission(session, arg string) chan json.RawMessage {
	a.mu.Lock()
	a.nextID++
	ask := json.RawMessage(strconv.Itoa(a.nextID))
	answer := make(chan json.RawMessage, 1)
	a.pending[string(ask)] = answer
	a.mu.Unlock()
	run, call, kind, input := "rm -rf build", "ask", "execute", map[string]any{"command": "rm -rf build"}
	if title, other := strings.CutPrefix(arg, "other "); other {
		run, call, kind, input = title, "ask-"+string(ask), "other", map[string]any{}
	} else if arg != "" {
		run, call, input = arg, "ask-"+string(ask), map[string]any{"command": arg}
	}
	a.send(map[string]any{"jsonrpc": "2.0", "id": ask, "method": "session/request_permission", "params": map[string]any{"sessionId": session, "toolCall": map[string]any{"toolCallId": call, "title": run, "kind": kind, "rawInput": input}, "options": []any{
		map[string]any{"optionId": "no", "name": "No", "kind": "reject_once"},
		map[string]any{"optionId": "once", "name": "Once", "kind": "allow_once"},
		map[string]any{"optionId": "always", "name": "Always", "kind": "allow_always"},
	}}})
	return answer
}
