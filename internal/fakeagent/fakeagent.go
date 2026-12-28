package fakeagent

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/harness"
)

type Harness string

const (
	Claude Harness = "claude"
	Codex  Harness = "codex"
	Plug   Harness = "plug"
)

const (
	configName                 = "fakeagent.json"
	plugPluginName             = "attn-plug"
	attnName                   = "attn"
	tripwireExitCode           = 97
	folderTrustRefusedExitCode = 1
	roleAgent                  = "agent"
	rolePlugin                 = "plugin"
	methodBooting              = "booting"
	methodLaunched             = "launched"
	methodParked               = "parked"
	methodResumed              = "resumed"
	methodUnexpected           = "unexpected"
	methodExiting              = "exiting"
	methodPrompted             = "prompted"
	methodReply                = "reply"
	methodInput                = "input"
	methodReplyLate            = "reply_after_stop"
	methodReplyBg              = "reply_leaving_background_work"
	methodLaunchBg             = "launch_background"
	methodStream               = "stream"
	methodSubagent             = "subagent"
	methodDropSubs             = "delete_subagent_transcripts"
	methodHalt                 = "halt"
	methodExit                 = "exit"
	methodStopRead             = "stop_reading_terminal"
	methodHoldScreen           = "hold_screen"
	methodReleaseScreen        = "release_screen"
	methodStatus               = "program_status"
	methodSuggestion           = "claude_suggestion"
	methodModNext              = "mod_next"
	methodModEsc               = "mod_esc"
	methodModReload            = "mod_reload"
	methodModStop              = "mod_stop_polling"
	methodCrashSrv             = "crash_app_server"
	methodHoldRejoin           = "hold_rejoin"
	methodFreeRejoin           = "release_rejoin"
	methodTranscript           = "transcript_written"
	methodWorldTime            = "world_time"
	signalExitBase             = 128
)

type config struct {
	Control      string        `json:"control"`
	Bin          string        `json:"bin"`
	ToolHome     string        `json:"tool_home"`
	CodexHome    string        `json:"codex_home"`
	Harnesses    []Harness     `json:"harnesses"`
	ClaudeStream *ClaudeStream `json:"claude_stream,omitempty"`
}

type launch struct {
	Role           string   `json:"role"`
	Harness        Harness  `json:"harness"`
	Pid            int      `json:"pid"`
	Argv           []string `json:"argv"`
	Env            []string `json:"env"`
	Cwd            string   `json:"cwd,omitempty"`
	AttnSessionID  string   `json:"attn_session_id,omitempty"`
	ConversationID string   `json:"conversation_id,omitempty"`
	Resumed        bool     `json:"resumed,omitempty"`
	ResumePicker   bool     `json:"resume_picker,omitempty"`
	Yolo           bool     `json:"yolo,omitempty"`
	PollsAsMod     bool     `json:"polls_as_mod,omitempty"`
	Error          string   `json:"error,omitempty"`
}

type bootingParams struct {
	AttnSessionID string `json:"attn_session_id"`
	Role          string `json:"role,omitempty"`
}

type unexpectedLaunch struct {
	Argv   []string `json:"argv"`
	Reason string   `json:"reason"`
}

type textParams struct {
	Text string `json:"text"`
}

type promptedResult struct {
	Text           string `json:"text"`
	ConversationID string `json:"conversation_id"`
	ThroughMod     bool   `json:"through_mod"`
	AsUser         bool   `json:"as_user"`
}

type exitParams struct {
	Code int `json:"code"`
}

var programs = map[string]func(config) int{
	string(Claude): runClaude,
	string(Codex):  runCodex,
	string(Plug):   runPlugTerminal,
	plugPluginName: runPlugDriver,
	attnName:       runAttnTripwire,
	miseName:       runMise,
}

func Main() {
	name := filepath.Base(os.Args[0])
	if name == winsizeProgram {
		os.Exit(runWinsize())
	}
	if name == ClaudeExitObserverName {
		os.Exit(runExitObserver(os.Args[1:]))
	}
	if name == LanguageServerName {
		os.Exit(runLanguageServer())
	}
	if name == ACPAgentName {
		os.Exit(runACPAgent(os.Args[1:]))
	}
	if name == ScriptedACPAgentName || name == CodexACPAgentName || name == OpenCodeACPAgentName || name == PiACPAgentName {
		os.Exit(runScriptedACP(name))
	}
	if name == string(Pi) {
		os.Exit(runPi())
	}
	if name == string(Attnx) {
		os.Exit(runAttnx())
	}
	if journal, ok := recordedACPAgents[name]; ok {
		os.Exit(runRecordedACP(journal))
	}
	program, ok := programs[name]
	if !ok {
		fmt.Fprintf(os.Stderr, "fakeagent: run as %q; it runs only under the names a test world links to it\n", name)
		os.Exit(2)
	}
	cfg, err := loadConfig(programDir())
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s: %v\n", name, err)
		os.Exit(1)
	}
	harness := Harness(name)
	if name == plugPluginName {
		harness = Plug
	}
	if name != attnName && name != miseName && !slices.Contains(cfg.Harnesses, harness) {
		if isCodexVersionProbe(name, os.Args[1:]) || asksForModels(name, os.Args[1:]) {
			fmt.Fprintf(os.Stderr, "%s: command not found\n", name)
			os.Exit(127)
		}
		os.Exit(tripwire(cfg, name, fmt.Sprintf("%s spawned in a world that did not install it", name)))
	}
	os.Exit(program(cfg))
}

func isCodexVersionProbe(name string, args []string) bool {
	return name == string(Codex) && (slices.Equal(args, []string{"--version"}) || slices.Equal(args, []string{"doctor", "--json"}))
}

// asksForModels says that attn asks which models the program offers, as it does before a start or a save, and starts
// nothing with it.
func asksForModels(name string, args []string) bool {
	switch Harness(name) {
	case Codex:
		return slices.Equal(args, []string{"app-server"})
	case Claude:
		names := func(arg string) bool { return arg == "--model" || strings.HasPrefix(arg, "--model=") }
		return slices.Contains(args, "--no-session-persistence") && slices.Contains(args, "--tools=") && !slices.ContainsFunc(args, names)
	}
	return false
}

func programDir() string {
	path := os.Args[0]
	if !strings.ContainsRune(path, filepath.Separator) {
		if resolved, err := exec.LookPath(path); err == nil {
			path = resolved
		}
	}
	return filepath.Dir(path)
}

func loadConfig(dir string) (config, error) {
	data, err := os.ReadFile(filepath.Join(dir, configName))
	if err != nil {
		return config{}, err
	}
	var cfg config
	if err := json.Unmarshal(data, &cfg); err != nil {
		return config{}, fmt.Errorf("decode %s: %w", configName, err)
	}
	return cfg, nil
}

func runAttnTripwire(cfg config) int {
	return tripwire(cfg, attnName, "attn ran in a world that links no attn binary")
}

func tripwire(cfg config, program, reason string) int {
	fmt.Fprintf(os.Stderr, "fake %s: %s\n", program, reason)
	if control, err := dialControl(cfg, nil); err == nil {
		_ = control.start().call(context.Background(), methodUnexpected, unexpectedLaunch{Argv: os.Args, Reason: reason}, nil)
	}
	return tripwireExitCode
}

// transcriptReports is this process's control peer, which hears about every transcript write before the write returns.
var transcriptReports atomic.Pointer[rpcPeer]

func dialControl(cfg config, handle rpcHandler) (*rpcPeer, error) {
	conn, err := net.Dial("unix", cfg.Control)
	if err != nil {
		return nil, fmt.Errorf("dial control socket: %w", err)
	}
	peer := newRPCPeer(conn, handle)
	transcriptReports.CompareAndSwap(nil, peer)
	return peer, nil
}

type conversation interface {
	launch() launch
	initialPrompt() string
	begin(term *terminal) error
	submit(prompt string) error
	reply(text string, afterStop bool) error
}

type backgroundReplier interface {
	replyLeavingBackgroundWork(text, task string) error
}

type backgroundLauncher interface {
	launchBackground(id, description, command string) error
}

type halter interface {
	halt() error
}

type transcriptAuthor interface {
	stream(text string) error
	subagent(text string) error
	deleteSubagentTranscripts() error
}

type promptSubmission struct {
	text         string
	conversation string
	throughMod   bool
	asUser       bool
	err          error
}

type agent struct {
	term    *terminal
	conv    conversation
	control *rpcPeer
	turn    sync.Mutex
	prompts chan promptSubmission
}

func serve(cfg config, style composer, conv conversation) int {
	term, err := openTerminal(style)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake agent: %v\n", err)
		return 1
	}
	a := &agent{term: term, conv: conv, prompts: make(chan promptSubmission, 16)}
	if plug, ok := conv.(*plugTerminal); ok {
		plug.agent = a
	}
	if a.control, err = dialControl(cfg, a.handle); err != nil {
		fmt.Fprintf(os.Stderr, "fake agent: %v\n", err)
		return 1
	}
	a.control.start()
	term.control = a.control
	var boot bootingResult
	if err := a.control.call(context.Background(), methodBooting, bootingParams{AttnSessionID: string(harness.TerminalFromEnv())}, &boot); err != nil {
		return 1
	}
	if boot.Exit {
		term.print(boot.Screen)
		return boot.Code
	}
	if boot.WaitForEnter {
		term.print(boot.Screen)
		if err := term.awaitEnter(); err != nil {
			return 1
		}
		term.write("\x1b[2J\x1b[H" + term.composer())
	}
	if boot.FolderTrust && !claudeTrustsCurrentFolder(cfg.ToolHome) {
		term.print(claudeFolderTrustScreen)
		trusted, err := term.awaitFolderTrustAnswer()
		if err != nil || !trusted {
			return folderTrustRefusedExitCode
		}
		term.write("\x1b[2J\x1b[H" + term.composer())
	}
	began := conv.begin(term)
	report := conv.launch()
	report.Role = roleAgent
	report.Pid = os.Getpid()
	report.Argv = os.Args
	report.Env = os.Environ()
	report.Cwd, _ = os.Getwd()
	report.AttnSessionID = string(harness.TerminalFromEnv())
	if report.AttnSessionID == "" {
		began = errors.Join(began, errors.New("ATTN_TERMINAL_ID is not set"))
	}
	if began != nil {
		report.Error = began.Error()
	}
	if err := a.control.call(context.Background(), methodLaunched, report, nil); err != nil || began != nil {
		return 1
	}
	a.exitOnSignal()
	if modded, ok := conv.(interface{ startMod(*agent) }); ok {
		modded.startMod(a)
	}
	if prompt := conv.initialPrompt(); strings.TrimSpace(prompt) != "" {
		a.term.echo(prompt)
		a.submit(prompt)
	}
	go term.readLines(a.submit)
	<-a.control.done
	return 0
}

func (a *agent) submit(prompt string) {
	a.place(promptSubmission{text: prompt, asUser: true})
}

func (a *agent) placeThroughMod(prompt string, asUser bool) {
	a.place(promptSubmission{text: prompt, throughMod: true, asUser: asUser})
}

func (a *agent) place(submission promptSubmission) {
	a.turn.Lock()
	submission.err = a.conv.submit(submission.text)
	submission.conversation = a.conv.launch().ConversationID
	a.turn.Unlock()
	a.prompts <- submission
}

func (a *agent) handle(_ *rpcPeer, method string, params json.RawMessage) (any, error) {
	switch method {
	case methodInput:
		var p textParams
		if err := json.Unmarshal(params, &p); err != nil {
			return nil, err
		}
		a.term.echo(p.Text)
		a.submit(p.Text)
		return struct{}{}, nil
	case methodPrompted:
		submitted := <-a.prompts
		return promptedResult{Text: submitted.text, ConversationID: submitted.conversation, ThroughMod: submitted.throughMod, AsUser: submitted.asUser}, submitted.err
	case methodReply, methodReplyLate:
		var p textParams
		if err := json.Unmarshal(params, &p); err != nil {
			return nil, err
		}
		a.turn.Lock()
		defer a.turn.Unlock()
		return struct{}{}, a.conv.reply(p.Text, method == methodReplyLate)
	case methodLaunchBg:
		var p backgroundLaunchParams
		if err := json.Unmarshal(params, &p); err != nil {
			return nil, err
		}
		launcher, ok := a.conv.(backgroundLauncher)
		if !ok {
			return nil, fmt.Errorf("%T does not script %s", a.conv, method)
		}
		a.turn.Lock()
		defer a.turn.Unlock()
		return struct{}{}, launcher.launchBackground(p.ID, p.Description, p.Command)
	case methodReplyBg:
		var p backgroundReplyParams
		if err := json.Unmarshal(params, &p); err != nil {
			return nil, err
		}
		replier, ok := a.conv.(backgroundReplier)
		if !ok {
			return nil, fmt.Errorf("%T does not script %s", a.conv, method)
		}
		a.turn.Lock()
		defer a.turn.Unlock()
		return struct{}{}, replier.replyLeavingBackgroundWork(p.Text, p.Task)
	case methodStream, methodSubagent, methodDropSubs:
		var p textParams
		if err := json.Unmarshal(params, &p); err != nil {
			return nil, err
		}
		author, ok := a.conv.(transcriptAuthor)
		if !ok {
			return nil, fmt.Errorf("%T does not script %s", a.conv, method)
		}
		a.turn.Lock()
		defer a.turn.Unlock()
		switch method {
		case methodStream:
			return struct{}{}, author.stream(p.Text)
		case methodSubagent:
			return struct{}{}, author.subagent(p.Text)
		default:
			return struct{}{}, author.deleteSubagentTranscripts()
		}
	case methodGuardian:
		return a.handleGuardian(params)
	case methodCodexSettings:
		return a.handleCodexSettings(params)
	case methodReplyUnheard:
		return a.replyUnheard(params)
	case methodHalt:
		halting, ok := a.conv.(halter)
		if !ok {
			return nil, fmt.Errorf("%T does not script a halt", a.conv)
		}
		a.turn.Lock()
		defer a.turn.Unlock()
		return struct{}{}, halting.halt()
	case methodModNext, methodModTool, methodModAbortLands, methodModEsc, methodModReload, methodModStop, methodModPause, methodModResume, methodModGiveBack, methodModReaddressHeld,
		methodModCompactOutcome, methodModCompactHold, methodModCompactArrived, methodModCompactRelease, methodModCompactReport,
		methodModAckHold, methodModAckArrived, methodModAckRelease, methodModSubmitHold, methodModSubmitRelease, methodModStoppedAgo,
		methodModTurnEndHold, methodModTurnEndRelease:
		modded, ok := a.conv.(*claude)
		if !ok || modded.mod == nil {
			return nil, fmt.Errorf("%T has no mod to script %s", a.conv, method)
		}
		return modded.mod.handle(a, method, params)
	case methodAskApproval, methodDismiss, methodAnswered:
		return a.handleModal(method)
	case methodStopRead:
		return struct{}{}, a.term.stopReading()
	case methodHoldScreen:
		return struct{}{}, a.term.holdScreen()
	case methodReleaseScreen:
		return struct{}{}, a.term.releaseScreen()
	case methodStatus:
		var p textParams
		if err := json.Unmarshal(params, &p); err != nil {
			return nil, err
		}
		a.term.programStatus(p.Text)
		if modded, ok := a.conv.(*claude); ok {
			switch {
			case strings.HasPrefix(p.Text, "state=working"):
				modded.mod.turnStarted()
			case strings.HasPrefix(p.Text, "state=error"):
				modded.mod.turnCompleted(false)
			}
		}
		return struct{}{}, nil
	case methodSuggestion:
		var p textParams
		if err := json.Unmarshal(params, &p); err != nil {
			return nil, err
		}
		a.term.claudeSuggestion(p.Text)
		return struct{}{}, nil
	case methodHoldRejoin, methodFreeRejoin:
		remote, ok := a.conv.(*codexRemote)
		if !ok {
			return nil, fmt.Errorf("%T has no app-server to rejoin", a.conv)
		}
		if method == methodHoldRejoin {
			remote.holdRejoin()
			return struct{}{}, nil
		}
		return struct{}{}, remote.releaseRejoin()
	case methodCrashSrv:
		remote, ok := a.conv.(*codexRemote)
		if !ok {
			return nil, fmt.Errorf("%T has no app-server to crash", a.conv)
		}
		return struct{}{}, remote.crashServer()
	case methodExit:
		var p exitParams
		if err := json.Unmarshal(params, &p); err != nil {
			return nil, err
		}
		a.exit(p.Code)
		return nil, nil
	default:
		return nil, fmt.Errorf("unknown method %q", method)
	}
}

func (a *agent) exitOnSignal() {
	signals := make(chan os.Signal, 1)
	signal.Notify(signals, syscall.SIGHUP, syscall.SIGTERM, syscall.SIGINT)
	go func() {
		sig := (<-signals).(syscall.Signal)
		a.exit(signalExitBase + int(sig))
	}()
}

func (a *agent) exit(code int) {
	_ = a.control.call(context.Background(), methodExiting, exitParams{Code: code}, nil)
	os.Exit(code)
}

var errPeerClosed = errors.New("peer closed the connection")

type rpcMessage struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      json.RawMessage `json:"id,omitempty"`
	Method  string          `json:"method,omitempty"`
	Params  json.RawMessage `json:"params,omitempty"`
	Result  json.RawMessage `json:"result,omitempty"`
	Error   *rpcError       `json:"error,omitempty"`
}

type rpcError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

type rpcHandler func(p *rpcPeer, method string, params json.RawMessage) (any, error)

type rpcPeer struct {
	conn      net.Conn
	handle    rpcHandler
	writeMu   sync.Mutex
	mu        sync.Mutex
	nextID    uint64
	pending   map[string]chan rpcMessage
	done      chan struct{}
	answering sync.WaitGroup
}

func newRPCPeer(conn net.Conn, handle rpcHandler) *rpcPeer {
	return &rpcPeer{conn: conn, handle: handle, pending: map[string]chan rpcMessage{}, done: make(chan struct{})}
}

func (p *rpcPeer) start() *rpcPeer {
	go p.read()
	return p
}

func (p *rpcPeer) read() {
	defer close(p.done)
	reader := bufio.NewReader(p.conn)
	for {
		line, err := reader.ReadBytes('\n')
		if line = bytes.TrimSpace(line); len(line) > 0 {
			var msg rpcMessage
			if json.Unmarshal(line, &msg) == nil {
				p.dispatch(msg)
			}
		}
		if err != nil {
			return
		}
	}
}

func (p *rpcPeer) dispatch(msg rpcMessage) {
	if msg.Method != "" {
		p.answering.Go(func() { p.answer(msg) })
		return
	}
	p.mu.Lock()
	waiter := p.pending[string(msg.ID)]
	delete(p.pending, string(msg.ID))
	p.mu.Unlock()
	if waiter != nil {
		waiter <- msg
	}
}

func (p *rpcPeer) answer(msg rpcMessage) {
	var result any
	err := fmt.Errorf("unknown method %q", msg.Method)
	if p.handle != nil {
		result, err = p.handle(p, msg.Method, msg.Params)
	}
	if len(msg.ID) == 0 {
		return
	}
	reply := rpcMessage{JSONRPC: "2.0", ID: msg.ID}
	if err != nil {
		reply.Error = &rpcError{Code: -32603, Message: err.Error()}
	} else if reply.Result, err = json.Marshal(result); err != nil {
		reply.Error = &rpcError{Code: -32603, Message: err.Error()}
	}
	_ = p.write(reply)
}

func (p *rpcPeer) call(ctx context.Context, method string, params, result any) error {
	p.mu.Lock()
	p.nextID++
	id := json.RawMessage(fmt.Sprint(p.nextID))
	waiter := make(chan rpcMessage, 1)
	p.pending[string(id)] = waiter
	p.mu.Unlock()
	forget := func() {
		p.mu.Lock()
		delete(p.pending, string(id))
		p.mu.Unlock()
	}
	if err := p.send(id, method, params); err != nil {
		forget()
		return err
	}
	select {
	case msg := <-waiter:
		return decodeReply(msg, result)
	case <-p.done:
		select {
		case msg := <-waiter:
			return decodeReply(msg, result)
		default:
			return errPeerClosed
		}
	case <-ctx.Done():
		forget()
		return ctx.Err()
	}
}

func (p *rpcPeer) notify(method string, params any) error {
	return p.send(nil, method, params)
}

func (p *rpcPeer) send(id json.RawMessage, method string, params any) error {
	raw, err := json.Marshal(params)
	if err != nil {
		return err
	}
	return p.write(rpcMessage{JSONRPC: "2.0", ID: id, Method: method, Params: raw})
}

func (p *rpcPeer) write(msg rpcMessage) error {
	data, err := json.Marshal(msg)
	if err != nil {
		return err
	}
	p.writeMu.Lock()
	defer p.writeMu.Unlock()
	_, err = p.conn.Write(append(data, '\n'))
	return err
}

func (p *rpcPeer) close() {
	_ = p.conn.Close()
	<-p.done
}

func decodeReply(msg rpcMessage, result any) error {
	if msg.Error != nil {
		return errors.New(msg.Error.Message)
	}
	if result == nil || len(msg.Result) == 0 {
		return nil
	}
	return json.Unmarshal(msg.Result, result)
}

func appendLines(path string, lines ...any) error {
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return err
	}
	var buf bytes.Buffer
	for _, line := range lines {
		data, err := json.Marshal(line)
		if err != nil {
			return err
		}
		buf.Write(append(data, '\n'))
	}
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_APPEND, 0o600)
	if err != nil {
		return err
	}
	if _, err := f.Write(buf.Bytes()); err != nil {
		f.Close()
		return err
	}
	if err := f.Close(); err != nil {
		return err
	}
	return reportTranscriptWrite()
}

func reportTranscriptWrite() error {
	control := transcriptReports.Load()
	if control == nil {
		return nil
	}
	ctx, cancel := context.WithTimeout(context.Background(), HangGuard)
	defer cancel()
	return control.call(ctx, methodTranscript, struct{}{}, nil)
}

// worldTime is the time a fake dates an event by: the one its test's world dates events by, which the world's steps move.
func worldTime() time.Time {
	var at time.Time
	control := transcriptReports.Load()
	if control == nil {
		return time.Now()
	}
	ctx, cancel := context.WithTimeout(context.Background(), HangGuard)
	defer cancel()
	if err := control.call(ctx, methodWorldTime, struct{}{}, &at); errors.Is(err, context.DeadlineExceeded) {
		panic("the test's world did not tell its time: " + err.Error())
	} else if err != nil {
		return time.Now()
	}
	return at
}

func now() string {
	return worldTime().UTC().Format(time.RFC3339Nano)
}

type flagSpec struct {
	values   map[string]bool
	variadic map[string]bool
	optional map[string]bool
}

type parsedArgs struct {
	values      map[string][]string
	positionals []string
	afterDashes []string
}

func (a parsedArgs) value(names ...string) string {
	for _, name := range names {
		if values := a.values[name]; len(values) > 0 {
			return values[len(values)-1]
		}
	}
	return ""
}

func (a parsedArgs) has(names ...string) bool {
	for _, name := range names {
		if _, ok := a.values[name]; ok {
			return true
		}
	}
	return false
}

func (spec flagSpec) parse(args []string) parsedArgs {
	parsed := parsedArgs{values: map[string][]string{}}
	for i := 0; i < len(args); i++ {
		arg := args[i]
		if arg == "--" {
			parsed.afterDashes = args[i+1:]
			break
		}
		if !strings.HasPrefix(arg, "-") || arg == "-" {
			parsed.positionals = append(parsed.positionals, arg)
			continue
		}
		name, inline, hasInline := strings.Cut(arg, "=")
		switch {
		case hasInline:
			parsed.values[name] = append(parsed.values[name], inline)
		case spec.values[name] && i+1 < len(args):
			i++
			parsed.values[name] = append(parsed.values[name], args[i])
		case spec.variadic[name]:
			values := parsed.values[name]
			for i+1 < len(args) && !strings.HasPrefix(args[i+1], "-") {
				i++
				values = append(values, args[i])
			}
			parsed.values[name] = values
		case spec.optional[name] && i+1 < len(args) && !strings.HasPrefix(args[i+1], "-"):
			i++
			parsed.values[name] = append(parsed.values[name], args[i])
		default:
			parsed.values[name] = append(parsed.values[name], "")
		}
	}
	return parsed
}
