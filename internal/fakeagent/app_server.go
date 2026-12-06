package fakeagent

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"net"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/effectrpc"
	"github.com/victorarias/attn/internal/harness"
)

const (
	Sigma                  = Harness("sigma")
	SampleServer           = Harness("sample-server")
	serverIdleGrace        = 30 * time.Second // the real Sigma server's, docs/internal/harnesses/sigma.md
	serverProtocol         = 9
	methodServerFakeReply  = "attn-fake/reply"
	methodAwaitInterrupt   = "await_interrupt"
	methodFailRun          = "fail_run"
	methodSignIn           = "sign_in"
	methodServerStarted    = "started"
	methodLoseNextSubmit   = "lose_next_submit"
	methodRefuseNextSubmit = "refuse_next_submit"
	methodRefuseNextStart  = "refuse_next_start"
	methodQueueFromTile    = "queue_from_tile"
	methodSubmissions      = "submissions"
	methodCompactions      = "compactions"
	methodAnswerCompact    = "answer_compact"
	methodReplyWorkerWaits = "reply_while_a_worker_waits"
	methodEndIdleGrace     = "end_idle_grace"
)

type appServerFlavor struct {
	harness      Harness
	role         string
	homeVariable string
	homeDir      string
	rootVariable string
	views        bool
	socket       func(home string) string
	hello        map[string]any
	completions  bool
	steers       bool
	compacts     bool
	ephemeral    bool
	callerHeader string
}

var appServerFlavors = map[Harness]appServerFlavor{
	Sigma: {
		harness: Sigma, role: "sigma-server", homeVariable: "SIGMA_HOME", homeDir: "sg", rootVariable: "SIGMA_ROOT_CONVERSATION",
		socket: func(home string) string { return filepath.Join(home, "sigma.sock") },
		hello:  map[string]any{"version": "fake", "protocol": serverProtocol},
		steers: true, compacts: true, ephemeral: true, callerHeader: "Sigma-Root-Conversation",
	},
	SampleServer: {
		harness: SampleServer, role: "sample-server-server", homeVariable: "SAMPLE_SERVER_HOME", homeDir: "ss", rootVariable: "SAMPLE_SERVER_ROOT_CONVERSATION",
		socket:      func(home string) string { return filepath.Join(home, "sample-server.sock") },
		hello:       map[string]any{"server": "sample-server", "version": "fake", "protocol": serverProtocol},
		completions: true, callerHeader: "Sample-Server-Root-Conversation", views: true,
	},
}

var serverViewComposer = composer{prompt: "PROMPT "}

var serverViewFlags = flagSpec{values: map[string]bool{"--conversation": true, "--provider": true, "--model": true, "--effort": true, "--instructions": true, "--target": true, "--mcp-server": true, "--mcp-description": true}}

func appServerProgram(h Harness) func(config) int {
	flavor := appServerFlavors[h]
	return func(cfg config) int {
		if len(os.Args) > 1 && os.Args[1] == "serve" {
			return runAppServer(cfg, flavor)
		}
		if !flavor.views {
			fmt.Fprintf(os.Stderr, "%s has no command but serve\n", flavor.harness)
			return 2
		}
		return serve(cfg, serverViewComposer, &serverView{flavor: flavor, args: serverViewFlags.parse(os.Args[1:])})
	}
}

type serverView struct {
	flavor       appServerFlavor
	args         parsedArgs
	client       *effectrpc.Client
	conversation string
}

func (n *serverView) launch() launch {
	return launch{Harness: n.flavor.harness, ConversationID: n.conversation, Yolo: n.args.has("--auto")}
}

func (n *serverView) initialPrompt() string { return strings.Join(n.args.afterDashes, " ") }

func (n *serverView) begin(*terminal) error {
	n.conversation = n.args.value("--conversation")
	if n.conversation == "" {
		n.conversation = uuid.NewString()
	}
	socket := n.flavor.socket(os.Getenv(n.flavor.homeVariable))
	deadline := time.Now().Add(HangGuard)
	for {
		client, err := n.flavor.connect(context.Background(), socket)
		if err == nil {
			n.client = client
			break
		}
		if time.Now().After(deadline) {
			return fmt.Errorf("no %s server answered at %s: %w", n.flavor.harness, socket, err)
		}
		time.Sleep(20 * time.Millisecond)
	}
	cwd, err := os.Getwd()
	if err != nil {
		return err
	}
	start := map[string]any{"id": n.conversation, "cwd": cwd}
	if n.args.has("--auto") {
		start["approvals"] = "auto"
	}
	for flag, key := range map[string]string{"--provider": "provider", "--model": "model", "--effort": "effort", "--instructions": "instructions", "--target": "target"} {
		if value := n.args.value(flag); value != "" {
			start[key] = value
		}
	}
	if name := n.args.value("--mcp-server"); name != "" {
		start["mcpServers"] = []ServerMCPServer{{Name: name, Description: n.args.value("--mcp-description")}}
	}
	return n.call("conversation/start", start)
}

func (n *serverView) submit(prompt string) error {
	return n.call("conversation/submit", map[string]any{"conversation": n.conversation, "requestId": uuid.NewString(), "author": n.author(), "text": prompt})
}

func (n *serverView) author() ServerAuthor { return ServerAuthor{ID: "you", Name: "you"} }

func (n *serverView) reply(text string, _ bool) error {
	return n.call(methodServerFakeReply, map[string]any{"conversation": n.conversation, "text": text})
}

func (n *serverView) call(method string, params any) error {
	ctx, cancel := context.WithTimeout(context.Background(), HangGuard)
	defer cancel()
	return n.client.Call(ctx, method, params, nil)
}

type serverFrame struct {
	ID     *uint64         `json:"id"`
	Method string          `json:"method"`
	Params json.RawMessage `json:"params"`
}

type ServerAuthor struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

func parseAuthor(method string, raw json.RawMessage) (ServerAuthor, string) {
	if !slices.Contains([]string{"conversation/submit", "conversation/interrupt", "conversation/compact", "conversation/fork", "conversation/continue", "conversation/select_model", "conversation/background", "job/stop", "approval/resolve"}, method) {
		return ServerAuthor{}, ""
	}
	var author ServerAuthor
	if err := json.Unmarshal(raw, &author); err != nil || author.ID == "" || author.Name == "" {
		return ServerAuthor{}, "InvalidParams: author {id, name} is required"
	}
	return author, ""
}

type ServerSubmission struct {
	Conversation string
	RequestID    string
	Author       string
	AuthorID     string
	Text         string
	Steer        bool
}

type ServerProviderModels struct {
	Provider string        `json:"provider"`
	Models   []ServerModel `json:"models"`
}

// ServerProvider is one provider of the fake server's home, as models/list and providers/list answer it, named Name or
// else its ID.
// Status is ready, signed_out, not_installed or unavailable; a nil Ephemeral is left out, as a Sigma from before
// ephemeral was listed. SignIn lists its sign-in methods, the first one the one auth/start runs. CanInstall says
// install/start can put its program here while it is not_installed.
type ServerProvider struct {
	ID         string        `json:"id"`
	Name       string        `json:"name,omitempty"`
	Models     []ServerModel `json:"models"`
	Status     string        `json:"status"`
	Ephemeral  *bool         `json:"ephemeral,omitempty"`
	SignIn     []string      `json:"signIn,omitempty"`
	Account    string        `json:"account,omitempty"`
	CanInstall bool          `json:"canInstall,omitempty"`
	// StaysSignedIn is why signing out leaves it signed in, as Sigma refuses the sign-out; empty when it signs out.
	StaysSignedIn string `json:"staysSignedIn,omitempty"`
}

func (p ServerProvider) ephemeralRefusal() string {
	switch {
	case p.Status != "ready":
		return "not signed in to " + p.ID
	case p.Ephemeral != nil && !*p.Ephemeral:
		return p.ID + " cannot answer an ephemeral run"
	}
	return ""
}

type ServerModel struct {
	ID            string   `json:"id"`
	Name          string   `json:"name"`
	Efforts       []string `json:"efforts"`
	DefaultEffort string   `json:"defaultEffort,omitempty"`
}

var serverProviders = []ServerProvider{
	{ID: "claude", Status: "ready", Models: []ServerModel{{ID: "opus", Name: "Opus", Efforts: []string{"low", "medium", "high"}}}},
	{ID: "openai", Status: "ready", Models: []ServerModel{{ID: "gpt-5.5", Name: "GPT-5.5", Efforts: []string{"low", "high"}, DefaultEffort: "high"}, {ID: "gpt-image", Name: "Image", Efforts: []string{}}}},
}

type ServerTarget struct {
	ID        string `json:"id"`
	Name      string `json:"name"`
	Available bool   `json:"available"`
	Detail    string `json:"detail"`
}

func ServerTargets(cwd string) []ServerTarget {
	return []ServerTarget{
		{ID: "local", Name: "this machine", Available: true, Detail: cwd},
		{ID: "devvm", Name: "shop-vm", Available: true, Detail: "running · project " + cwd},
		{ID: "gone", Name: "gone-vm", Available: false, Detail: "the VM was deleted"},
	}
}

// serverListedConversation is a conversation as conversation/list answers it, its model as Sigma's ModelSelection.
type serverListedConversation struct {
	*ServerConversation
	Selection serverModelSelection `json:"model"`
}

type serverModelSelection struct {
	Provider string `json:"provider"`
	Model    string `json:"model,omitempty"`
	Effort   string `json:"effort,omitempty"`
}

type ServerConversation struct {
	ID            string            `json:"id"`
	Cwd           string            `json:"cwd"`
	Provider      string            `json:"provider,omitempty"`
	Model         string            `json:"model,omitempty"`
	Effort        string            `json:"effort,omitempty"`
	Approvals     string            `json:"approvals,omitempty"`
	Instructions  string            `json:"instructions,omitempty"`
	Target        string            `json:"target,omitempty"`
	MCPServers    []ServerMCPServer `json:"mcpServers,omitempty"`
	Fork          *ServerFork       `json:"fork,omitempty"`
	Lineage       *ServerLineage    `json:"lineage,omitempty"`
	Ended         map[string]any    `json:"ended,omitempty"`
	Status        string            `json:"status"`
	Answers       []ServerAnswer    `json:"answers,omitempty"`
	Continued     int               `json:"continued,omitempty"`
	Jobs          []ServerJob       `json:"jobs,omitempty"`
	jobsStarted   int
	holding       []serverHolding
	asking        []string
	requests      map[string]int
	submitted     int
	losesSubmit   bool
	refusesSubmit string
	waiting       []serverWithdrawn
	compactions   int
	compactedMid  int
	compactsWith  *ServerCompaction
}

// ServerAnswer is a person's answer that approval/resolve accepted.
type ServerAnswer struct {
	Approval string `json:"approval"`
	Allow    bool   `json:"allow"`
	Author   string `json:"author"`
}

type serverWithdrawn struct {
	Submission int          `json:"submission"`
	RequestID  string       `json:"requestId"`
	Author     ServerAuthor `json:"author"`
	Text       string       `json:"text"`
}

// ServerFork is the conversation a fork was forked from, and the last entry it inherits.
type ServerFork struct {
	Of string `json:"of"`
	At int64  `json:"at"`
}

// ServerLineage places a child conversation under its parent and root conversation. A worker's lineage names its task.
type ServerLineage struct {
	Parent string `json:"parent"`
	Root   string `json:"root"`
	Call   string `json:"call"`
	Title  string `json:"title"`
	Task   string `json:"task,omitempty"`
}

// ServerCompaction is how Sigma answers conversation/compact: compacted, nothing_to_compact, failed or stopped.
type ServerCompaction struct {
	Outcome string `json:"outcome"`
	Message string `json:"message,omitempty"`
}

type appServerConn struct {
	conn    net.Conn
	writeMu sync.Mutex
	watch   *uint64
	client  string
}

type appServer struct {
	flavor          appServerFlavor
	cfg             config
	control         *rpcPeer
	listener        net.Listener
	mu              sync.Mutex
	initializes     int
	watches         int
	seq             int
	conns           map[*appServerConn]bool
	convs           map[string]*ServerConversation
	submissions     map[string]chan ServerSubmission
	interrupts      map[string]chan struct{}
	idle            *time.Timer
	graceEnded      bool
	offline         chan struct{}
	mcp             map[string]mcpRegistration
	mcpChanged      chan struct{}
	transcripts     map[string]*serverTranscript
	nextEntry       int64
	nextCall        int
	watchers        []*serverWatcher
	timelines       []*timelineWatcher
	timelineMoved   chan struct{}
	timelineCount   map[string]int
	timelineCut     map[string]bool
	holdRows        bool
	heldRows        *heldRowsRead
	refuseMCP       string
	refuseList      string
	refuseStart     string
	answers         int
	providers       []ServerProvider
	healthRead      map[string]string
	states          map[stateTopic]map[string]map[string]any
	stateWatchers   []stateWatcher
	signInOwners    map[string]map[*appServerConn]bool
	installsStarted map[string]chan struct{}
	ephemeral       map[ephemeralKey]*rpcPeer
}

func runAppServer(cfg config, flavor appServerFlavor) int {
	if root := os.Getenv("ATTN_TEST_SERVER_CALLER_ENV"); root != "" {
		flavor.rootVariable = root
	}
	s := &appServer{flavor: flavor, cfg: cfg, ephemeral: map[ephemeralKey]*rpcPeer{}, conns: map[*appServerConn]bool{}, convs: map[string]*ServerConversation{}, submissions: map[string]chan ServerSubmission{}, interrupts: map[string]chan struct{}{}, mcp: map[string]mcpRegistration{}}
	control, err := dialControl(cfg, s.handleKit)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s serve: %v\n", flavor.harness, err)
		return 1
	}
	s.control = control
	control.start()
	var boot bootingResult
	if err := control.call(context.Background(), methodBooting, bootingParams{AttnSessionID: string(harness.TerminalFromEnv())}, &boot); err != nil {
		return 1
	}
	if boot.Exit {
		return boot.Code
	}
	s.answers = boot.Protocol
	s.providers = serverProviders
	if boot.Providers != nil {
		s.providers = boot.Providers
	}
	home := os.Getenv(flavor.homeVariable)
	if err := os.MkdirAll(home, 0o700); err != nil {
		fmt.Fprintf(os.Stderr, "fake %s serve: %v\n", flavor.harness, err)
		return 1
	}
	socket := flavor.socket(home)
	if conn, err := net.Dial("unix", socket); err == nil {
		_ = conn.Close()
		fmt.Fprintf(os.Stderr, "another server already serves %s\n", home)
		return 1
	}
	_ = os.Remove(socket)
	listener, err := net.Listen("unix", socket)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake %s serve: %v\n", flavor.harness, err)
		return 1
	}
	s.listener = listener
	s.loadState()
	report := launch{Role: flavor.role, Harness: flavor.harness, Pid: os.Getpid(), Argv: os.Args, Env: os.Environ()}
	if err := control.call(context.Background(), methodLaunched, report, nil); err != nil {
		return 1
	}
	signals := make(chan os.Signal, 1)
	signal.Notify(signals, syscall.SIGHUP, syscall.SIGTERM, syscall.SIGINT)
	go func() {
		<-signals
		s.stop()
	}()
	for {
		conn, err := listener.Accept()
		if err != nil {
			s.control.answering.Wait()
			return 0
		}
		c := &appServerConn{conn: conn}
		s.mu.Lock()
		s.conns[c] = true
		if s.idle != nil {
			s.idle.Stop()
		}
		s.mu.Unlock()
		go s.serveConn(c)
	}
}

func (s *appServer) stop() {
	_ = s.listener.Close()
	_ = os.Remove(s.listener.Addr().String())
}

func (s *appServer) idleSoon() {
	s.mu.Lock()
	defer s.mu.Unlock()
	if len(s.conns) == 0 {
		grace := serverIdleGrace
		if s.graceEnded {
			grace = 0
		}
		if s.idle != nil {
			s.idle.Stop()
		}
		s.idle = time.AfterFunc(grace, s.stop)
	}
}

func (s *appServer) endIdleGrace() {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.graceEnded = true
	if s.idle != nil && s.idle.Stop() {
		s.stop()
	}
}

func (s *appServer) serveConn(c *appServerConn) {
	lines := bufio.NewScanner(c.conn)
	lines.Buffer(make([]byte, 0, 64*1024), 16*1024*1024)
	for lines.Scan() {
		var f serverFrame
		if json.Unmarshal(lines.Bytes(), &f) != nil {
			continue
		}
		if f.ID == nil {
			if f.Method == "@effect/rpc/Ack" {
				s.timelineAcked(c, f.Params)
			}
			if f.Method == "@effect/rpc/Interrupt" {
				s.interruptRegistration(c, f.Params)
				var interrupted struct {
					RequestID uint64 `json:"requestId"`
				}
				if json.Unmarshal(f.Params, &interrupted) == nil {
					s.interruptEphemeral(c, interrupted.RequestID)
					s.mu.Lock()
					s.unwatchLocked(c, &interrupted.RequestID)
					s.unwatchTimelinesLocked(c, &interrupted.RequestID)
					s.unwatchStatesLocked(c, &interrupted.RequestID)
					s.mu.Unlock()
				}
			}
			continue
		}
		if f.Method == "ephemeral/run" && s.flavor.ephemeral {
			go s.runEphemeral(c, *f.ID, f.Params)
			continue
		}
		result, failure := s.handle(c, *f.ID, f.Method, f.Params)
		if failure == replyLost || ((f.Method == "status/watch" || f.Method == "conversation/watch" || f.Method == "timeline/watch" || f.Method == "auth/watch" || f.Method == "install/watch") && failure == "") {
			continue
		}
		c.reply(*f.ID, result, failure)
	}
	_ = c.conn.Close()
	s.mu.Lock()
	delete(s.conns, c)
	for name, r := range s.mcp {
		if r.conn == c {
			delete(s.mcp, name)
			s.mcpChangedLocked()
		}
	}
	s.unwatchLocked(c, nil)
	s.unwatchTimelinesLocked(c, nil)
	s.unwatchStatesLocked(c, nil)
	s.leaveSignInsLocked(c)
	s.mu.Unlock()
	s.idleSoon()
}

const replyLost = "\x00lost"

// refuse answers call id with Sigma's tagged error tag, saying message.
func (c *appServerConn) refuse(id uint64, tag, message string) {
	c.send(map[string]any{"jsonrpc": "2.0", "id": id, "error": map[string]any{
		"_tag": "Cause", "code": 0, "message": message,
		"data": []any{map[string]any{"_tag": "Fail", "error": map[string]any{"_tag": tag, "message": message}}},
	}})
}

func (c *appServerConn) reply(id uint64, result any, failure string) {
	if failure == "" {
		c.send(map[string]any{"jsonrpc": "2.0", "id": id, "result": result})
		return
	}
	c.send(map[string]any{"jsonrpc": "2.0", "id": id, "error": map[string]any{
		"_tag": "Cause", "code": 0, "message": failure,
		"data": []any{map[string]any{"_tag": "Fail", "error": map[string]any{"_tag": failure}}},
	}})
}

func (c *appServerConn) send(v any) {
	line, err := json.Marshal(v)
	if err != nil {
		return
	}
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	_, _ = c.conn.Write(append(line, '\n'))
}

func (s *appServer) handle(c *appServerConn, id uint64, method string, raw json.RawMessage) (any, string) {
	var p struct {
		ServerConversation
		Conversation string           `json:"conversation"`
		Text         string           `json:"text"`
		RequestID    string           `json:"requestId"`
		Author       json.RawMessage  `json:"author"`
		Client       string           `json:"client"`
		After        map[string]int64 `json:"after"`
		Steer        *bool            `json:"steer"`
		Refresh      bool             `json:"refresh"`
		Approval     string           `json:"approval"`
		Job          string           `json:"job"`
		Allow        bool             `json:"allow"`
		Selection    struct {
			Provider string `json:"provider"`
			Model    string `json:"model"`
			Effort   string `json:"effort"`
		} `json:"selection"`
	}
	_ = json.Unmarshal(raw, &p)
	if result, failure, handled := s.handleAuth(c, id, method, raw); handled {
		return result, failure
	}
	if p.Steer != nil && !s.flavor.steers {
		return nil, "InvalidParams: conversation/submit takes no steer"
	}
	author, refused := parseAuthor(method, p.Author)
	if refused != "" {
		return nil, refused
	}
	switch method {
	case "initialize":
		s.mu.Lock()
		c.client = p.Client
		if p.Client == "attn" {
			s.initializes++
		}
		offline := s.offline
		s.mu.Unlock()
		if offline != nil && c.client == "attn" {
			<-offline
		}
		hello := maps.Clone(s.flavor.hello)
		s.mu.Lock()
		if s.answers != 0 {
			hello["protocol"] = s.answers
		}
		s.mu.Unlock()
		return hello, ""
	case "models/list":
		models := []ServerProviderModels{}
		for _, p := range s.providers {
			models = append(models, ServerProviderModels{Provider: p.ID, Models: p.Models})
		}
		return models, ""
	case "providers/list":
		s.mu.Lock()
		defer s.mu.Unlock()
		if s.healthRead == nil || p.Refresh {
			s.healthRead = map[string]string{}
			for _, provider := range s.providers {
				s.healthRead[provider.ID] = provider.Status
			}
		}
		snapshots := []map[string]any{}
		for _, p := range s.providers {
			snapshots = append(snapshots, s.snapshotLocked(p))
		}
		return snapshots, ""
	case "targets/list":
		return ServerTargets(p.Cwd), ""
	case "conversation/start", "conversation/open":
		s.mu.Lock()
		defer s.mu.Unlock()
		if p.ID == "" {
			p.ID = uuid.NewString()
		}
		conv := s.convs[p.ID]
		if conv == nil && !targetAvailable(p.Target, p.Cwd) {
			return nil, "TargetUnavailable"
		}
		if refusal := s.refuseStart; conv == nil && refusal != "" {
			s.refuseStart = ""
			return nil, refusal
		}
		if conv == nil {
			conv = &p.ServerConversation
			conv.Status, conv.requests = "idle", map[string]int{}
			s.convs[p.ID] = conv
			s.appendLocked(p.ID, serverEntry{Kind: "started", Data: map[string]any{"author": author}})
		}
		return conv, ""
	case "conversation/fork":
		var fork struct {
			At int64 `json:"at"`
		}
		_ = json.Unmarshal(raw, &fork)
		s.mu.Lock()
		defer s.mu.Unlock()
		id, refused := s.forkLocked(p.Conversation, p.ID, fork.At, author)
		if refused != "" {
			return nil, refused
		}
		return map[string]any{"conversation": id}, ""
	case "conversation/list":
		if len(raw) > 0 && string(raw) != "null" {
			return nil, "InvalidParams: conversation/list takes no payload; Expected null"
		}
		s.mu.Lock()
		defer s.mu.Unlock()
		if s.refuseList != "" {
			return nil, s.refuseList
		}
		convs := make([]serverListedConversation, 0, len(s.convs))
		for _, conv := range s.convs {
			convs = append(convs, serverListedConversation{ServerConversation: conv, Selection: serverModelSelection{Provider: conv.Provider, Model: conv.Model, Effort: conv.Effort}})
		}
		return convs, ""
	case "conversation/submit":
		s.mu.Lock()
		conv := s.convs[p.Conversation]
		if conv == nil {
			s.mu.Unlock()
			return nil, "NoSuchConversation"
		}
		submission, admitted := conv.requests[p.RequestID]
		fresh := !admitted
		if refusal := conv.refusesSubmit; fresh && refusal != "" {
			conv.refusesSubmit = ""
			s.mu.Unlock()
			return nil, refusal
		}
		steer := p.Steer != nil && *p.Steer
		lost := fresh && conv.losesSubmit
		if fresh {
			conv.submitted++
			submission = conv.submitted
			conv.requests[p.RequestID] = submission
			s.appendLocked(p.Conversation, serverEntry{Kind: "input", Data: map[string]any{"author": author, "requestId": p.RequestID}, Model: []json.RawMessage{message("user", map[string]any{"content": p.Text})}})
			if conv.Status != "idle" {
				conv.waiting = append(conv.waiting, serverWithdrawn{Submission: submission, RequestID: p.RequestID, Author: author, Text: p.Text})
			}
		}
		if lost {
			conv.losesSubmit = false
			conv.Status = "working"
			s.offline = make(chan struct{})
			for other := range s.conns {
				if other.client == "attn" {
					_ = other.conn.Close()
				}
			}
		} else if fresh && conv.Status == "idle" {
			s.statusLocked(conv, "working", nil)
		}
		submitted := ServerSubmission{Conversation: p.Conversation, RequestID: p.RequestID, Author: author.Name, AuthorID: author.ID, Text: p.Text, Steer: steer}
		s.mu.Unlock()
		if fresh {
			s.submissionsOf(p.Conversation) <- submitted
		}
		if lost {
			return nil, replyLost
		}
		return map[string]any{"submission": submission, "requestId": p.RequestID, "status": "placed"}, ""
	case "conversation/interrupt":
		s.mu.Lock()
		conv := s.convs[p.Conversation]
		if conv == nil {
			s.mu.Unlock()
			return nil, "NoSuchConversation"
		}
		withdrawn := append([]serverWithdrawn{}, conv.waiting...)
		conv.waiting = nil
		interrupted := map[string]any{"author": author, "withdrawn": withdrawn}
		if p.RequestID != "" {
			interrupted["requestId"] = p.RequestID
		}
		s.appendLocked(p.Conversation, serverEntry{Kind: "interrupted", Data: interrupted})
		if conv.Status != "idle" {
			s.statusLocked(conv, "idle", s.endedLocked(conv, map[string]any{"outcome": "interrupted"}))
		} else {
			s.stopJobsLocked(conv, author)
		}
		s.mu.Unlock()
		s.interruptsOf(p.Conversation) <- struct{}{}
		return map[string]any{"withdrawn": withdrawn}, ""
	case "approval/resolve", "conversation/continue", "conversation/select_model", "conversation/background", "job/stop":
		s.mu.Lock()
		defer s.mu.Unlock()
		conv := s.convs[p.Conversation]
		if conv == nil {
			return nil, "NoSuchConversation"
		}
		switch method {
		case "conversation/background":
			return s.backgroundLocked(conv, author), ""
		case "job/stop":
			return s.stopJobLocked(c, id, conv, p.Job, author)
		case "approval/resolve":
			return s.resolveLocked(conv, p.Approval, p.Allow, author.Name)
		case "conversation/continue":
			if conv.Status != "idle" {
				return nil, "ConversationBusy"
			}
			if conv.Ended == nil || conv.Ended["outcome"] == "answered" {
				return nil, "NothingToContinue"
			}
			conv.Continued++
			conv.submitted++
			s.statusLocked(conv, "working", nil)
			return map[string]any{"submission": conv.submitted}, ""
		}
		if s.providerLocked(p.Selection.Provider) == nil {
			return nil, "UnknownProvider"
		}
		conv.Provider, conv.Model, conv.Effort = p.Selection.Provider, p.Selection.Model, p.Selection.Effort
		return nil, ""
	case "conversation/compact":
		if !s.flavor.compacts {
			return nil, "UnknownMethod"
		}
		s.mu.Lock()
		defer s.mu.Unlock()
		conv := s.convs[p.Conversation]
		if conv == nil {
			return nil, "NoSuchConversation"
		}
		answer := ServerCompaction{Outcome: "compacted"}
		if conv.compactsWith != nil {
			answer, conv.compactsWith = *conv.compactsWith, nil
		}
		if answer.Outcome == "compacted" {
			conv.compactions++
		}
		if conv.Status != "idle" {
			conv.compactedMid++
		}
		return answer, ""
	case methodServerFakeReply:
		return nil, s.end(p.Conversation, map[string]any{"outcome": "answered", "said": p.Text})
	case "mcp/register":
		return s.register(c, id, raw)
	case "conversation/watch":
		var watch struct {
			Window struct {
				From int64 `json:"from"`
			} `json:"window"`
		}
		_ = json.Unmarshal(raw, &watch)
		s.mu.Lock()
		defer s.mu.Unlock()
		return nil, s.watchLocked(c, id, p.Conversation, watch.Window.From)
	case "conversation/entries":
		s.mu.Lock()
		defer s.mu.Unlock()
		return s.entriesLocked(raw)
	case "timeline/watch":
		s.mu.Lock()
		defer s.mu.Unlock()
		return nil, s.watchTimelineLocked(c, id, p.Conversation)
	case "timeline/rows":
		s.mu.Lock()
		defer s.mu.Unlock()
		if s.holdRows {
			s.holdRows = false
			s.heldRows = &heldRowsRead{conn: c, id: id, params: raw}
			s.timelineMovedLocked()
			return nil, replyLost
		}
		return s.timelineRowsLocked(raw)
	case "status/watch":
		s.mu.Lock()
		defer s.mu.Unlock()
		c.watch = &id
		if c.client == "attn" {
			s.watches++
		}
		trees := []any{}
		for _, conv := range s.convs {
			if conv.Status != "idle" {
				trees = append(trees, map[string]any{"_tag": "tree", "conversation": conv.ID, "seq": s.seq, "status": conv.Status})
			}
		}
		items := []any{map[string]any{"_tag": "trees", "seq": s.seq, "trees": trees, "shown": []any{}}}
		for conversation, applied := range p.After {
			if conv := s.convs[conversation]; s.flavor.completions && conv != nil && conv.Status == "idle" && completionOf(conv.Ended) > applied {
				items = append(items, map[string]any{"_tag": "tree", "conversation": conversation, "status": "idle", "ended": conv.Ended})
			}
		}
		c.send(map[string]any{"jsonrpc": "2.0", "chunk": true, "id": id, "result": items})
		return nil, ""
	}
	return nil, "UnknownMethod"
}

// resolveLocked counts the first answer to a call that waits; a later one, or one to a call no longer waiting, is not
// accepted.
func (s *appServer) resolveLocked(conv *ServerConversation, approval string, allow bool, author string) (any, string) {
	waiting := slices.Index(conv.asking, approval)
	if waiting < 0 {
		if slices.ContainsFunc(conv.Answers, func(a ServerAnswer) bool { return a.Approval == approval }) {
			return map[string]any{"accepted": false}, ""
		}
		return nil, "NoSuchApproval"
	}
	conv.asking = slices.Delete(conv.asking, waiting, waiting+1)
	conv.Answers = append(conv.Answers, ServerAnswer{Approval: approval, Allow: allow, Author: author})
	if len(conv.asking) == 0 {
		s.statusLocked(conv, "working", nil)
	}
	return map[string]any{"accepted": true}, ""
}

func (s *appServer) providerLocked(id string) *ServerProvider {
	for i := range s.providers {
		if s.providers[i].ID == id {
			return &s.providers[i]
		}
	}
	return nil
}

func completionOf(ended map[string]any) int64 {
	completion, _ := ended["completion"].(int)
	return int64(completion)
}

func (s *appServer) endedLocked(conv *ServerConversation, ended map[string]any) map[string]any {
	if s.flavor.completions {
		ended["completion"] = conv.submitted
	}
	return ended
}

func (s *appServer) end(conversation string, ended map[string]any) string {
	s.mu.Lock()
	defer s.mu.Unlock()
	conv := s.convs[conversation]
	if conv == nil {
		return "NoSuchConversation"
	}
	runEnd := map[string]any{"outcome": ended["outcome"]}
	if said, answered := ended["said"].(string); answered {
		s.appendLocked(conversation, serverEntry{Kind: "assistant", Model: []json.RawMessage{message("assistant", map[string]any{"content": []any{map[string]any{"type": "text", "text": said}}})}})
		runEnd["answer"] = s.nextEntry
	}
	s.appendLocked(conversation, serverEntry{Kind: "run_end", Data: runEnd})
	s.statusLocked(conv, "idle", s.endedLocked(conv, ended))
	if s.offline != nil {
		close(s.offline)
		s.offline = nil
	}
	return ""
}

func (s *appServer) statusLocked(conv *ServerConversation, status string, ended map[string]any) {
	conv.Status = status
	if status == "idle" {
		conv.holding = nil
	}
	if ended != nil {
		conv.Ended = ended
	}
	s.seq++
	item := map[string]any{"_tag": "tree", "conversation": conv.ID, "seq": s.seq, "status": status}
	if ended != nil {
		item["ended"] = ended
	}
	for c := range s.conns {
		if c.watch != nil {
			c.send(map[string]any{"jsonrpc": "2.0", "chunk": true, "id": *c.watch, "result": []any{item}})
		}
	}
	s.pushTimelinesLocked(conv.ID)
}

func (s *appServer) submissionsOf(conversation string) chan ServerSubmission {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.submissions[conversation] == nil {
		s.submissions[conversation] = make(chan ServerSubmission, 16)
	}
	return s.submissions[conversation]
}

func (s *appServer) interruptsOf(conversation string) chan struct{} {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.interrupts[conversation] == nil {
		s.interrupts[conversation] = make(chan struct{}, 16)
	}
	return s.interrupts[conversation]
}

func (s *appServer) handleKit(_ *rpcPeer, method string, raw json.RawMessage) (any, error) {
	if result, err, handled := s.handleTranscriptKit(method, raw); handled {
		return result, err
	}
	if result, err, handled := s.handleTimelineKit(method, raw); handled {
		return result, err
	}
	if result, err, handled := s.handleJobsKit(method, raw); handled {
		return result, err
	}
	if result, err, handled := s.handleAuthKit(method, raw); handled {
		return result, err
	}
	var p serverThreadParams
	if err := json.Unmarshal(raw, &p); err != nil {
		return nil, err
	}
	switch method {
	case methodEndIdleGrace:
		s.endIdleGrace()
		return struct{}{}, nil
	case "control-counts":
		s.mu.Lock()
		defer s.mu.Unlock()
		return []int{s.initializes, s.watches}, nil
	case methodPrompted:
		select {
		case submitted := <-s.submissionsOf(p.ThreadID):
			return submitted, nil
		case <-time.After(HangGuard):
			return nil, fmt.Errorf("conversation %s took no prompt within %s", p.ThreadID, HangGuard)
		}
	case methodReply:
		return struct{}{}, failure(s.end(p.ThreadID, map[string]any{"outcome": "answered", "said": p.Text}))
	case methodSignIn:
		s.mu.Lock()
		defer s.mu.Unlock()
		for i := range s.providers {
			if s.providers[i].ID == p.Text {
				s.providers[i].Status = "ready"
				return struct{}{}, nil
			}
		}
		return nil, fmt.Errorf("no provider %s", p.Text)
	case methodFailRun:
		return struct{}{}, failure(s.end(p.ThreadID, map[string]any{"outcome": "failed", "message": p.Text}))
	case methodReplyWorkerWaits:
		s.mu.Lock()
		defer s.mu.Unlock()
		conv := s.convs[p.ThreadID]
		if conv == nil {
			return nil, fmt.Errorf("no conversation %s", p.ThreadID)
		}
		s.statusLocked(conv, "waiting", s.endedLocked(conv, map[string]any{"outcome": "answered", "said": p.Text}))
		return struct{}{}, nil
	case methodQueueFromTile:
		submit, _ := json.Marshal(map[string]any{"conversation": p.ThreadID, "requestId": uuid.NewString(), "text": p.Text, "author": ServerAuthor{ID: "tile", Name: "you"}})
		if _, refused := s.handle(nil, 0, "conversation/submit", submit); refused != "" {
			return nil, errors.New(refused)
		}
		return struct{}{}, nil
	case methodRefuseNextSubmit:
		s.mu.Lock()
		defer s.mu.Unlock()
		conv := s.convs[p.ThreadID]
		if conv == nil {
			return nil, fmt.Errorf("no conversation %s", p.ThreadID)
		}
		conv.refusesSubmit = p.Outcome
		return struct{}{}, nil
	case methodAskApproval, methodWork, methodLoseNextSubmit, methodSubmissions, methodServerStarted, methodCompactions, methodAnswerCompact:
		s.mu.Lock()
		defer s.mu.Unlock()
		conv := s.convs[p.ThreadID]
		if conv == nil {
			return nil, fmt.Errorf("no conversation %s", p.ThreadID)
		}
		switch method {
		case methodLoseNextSubmit:
			conv.losesSubmit = true
		case methodSubmissions:
			return conv.submitted, nil
		case methodCompactions:
			return []int{conv.compactions, conv.compactedMid}, nil
		case methodAnswerCompact:
			conv.compactsWith = &ServerCompaction{Outcome: p.Outcome, Message: p.Text}
		case methodServerStarted:
			return conv, nil
		case methodAskApproval:
			s.nextCall++
			approval := fmt.Sprintf("approval-%d", s.nextCall)
			conv.asking = append(conv.asking, approval)
			s.statusLocked(conv, "waiting", nil)
			return approval, nil
		default:
			s.statusLocked(conv, "working", nil)
		}
		return struct{}{}, nil
	case methodMCPRegistered:
		return s.registered(), nil
	case methodCallTool:
		return s.callTool(raw)
	case methodMCPHeader:
		return s.mcpHeader(raw)
	case methodFork:
		return s.fork(raw)
	case methodForks:
		return s.forks(raw)
	case methodRefuseNextStart:
		var refusal struct{ Code string }
		if err := json.Unmarshal(raw, &refusal); err != nil {
			return nil, err
		}
		s.mu.Lock()
		s.refuseStart = refusal.Code
		s.mu.Unlock()
		return struct{}{}, nil
	case methodRefuseList:
		var refusal struct{ Code string }
		if err := json.Unmarshal(raw, &refusal); err != nil {
			return nil, err
		}
		s.mu.Lock()
		s.refuseList = refusal.Code
		s.mu.Unlock()
		return struct{}{}, nil
	case methodAwaitMCP:
		return s.awaitMCP(raw)
	case methodRefuseMCP:
		var refusal struct{ Code string }
		if err := json.Unmarshal(raw, &refusal); err != nil {
			return nil, err
		}
		s.mu.Lock()
		s.refuseMCP = refusal.Code
		s.mu.Unlock()
		return struct{}{}, nil
	case methodAwaitInterrupt:
		select {
		case <-s.interruptsOf(p.ThreadID):
			return struct{}{}, nil
		case <-time.After(HangGuard):
			return nil, fmt.Errorf("conversation %s was not interrupted within %s", p.ThreadID, HangGuard)
		}
	case methodRunTool:
		s.mu.Lock()
		callerRoot := p.ThreadID
		if conv := s.convs[p.ThreadID]; conv != nil && conv.Lineage != nil && conv.Lineage.Root != "" {
			callerRoot = conv.Lineage.Root
		}
		s.mu.Unlock()
		cmd := exec.Command("/bin/sh", "-c", p.Text)
		cmd.Env = append(os.Environ(), s.flavor.rootVariable+"="+callerRoot)
		out, err := cmd.CombinedOutput()
		if err != nil {
			return nil, fmt.Errorf("%v: %s", err, out)
		}
		return promptedResult{Text: string(out), ConversationID: p.ThreadID}, nil
	}
	return nil, fmt.Errorf("unknown method %q", method)
}

func failure(tag string) error {
	if tag == "" {
		return nil
	}
	return errors.New(tag)
}

type AppServer struct {
	t      testing.TB
	flavor appServerFlavor
	fake   *fake
}

func (k *Kit) AppServer(h Harness) *AppServer {
	k.t.Helper()
	return k.AppServerAfter(h, 0)
}

func (k *Kit) AppServerAfter(h Harness, launched int) *AppServer {
	k.t.Helper()
	flavor := appServerFlavors[h]
	deadline := time.After(HangGuard)
	for {
		k.mu.Lock()
		var found *fake
		count := 0
		for _, f := range k.fakes {
			if f.Role == flavor.role {
				found = f
				count++
			}
		}
		k.mu.Unlock()
		if found != nil && count > launched {
			return &AppServer{t: k.t, flavor: flavor, fake: found}
		}
		select {
		case <-deadline:
			k.t.Fatalf("no %s server was launched within %s", h, HangGuard)
			return nil
		case <-time.After(20 * time.Millisecond):
		}
	}
}

func (k *Kit) AppServers(h Harness) int {
	k.mu.Lock()
	defer k.mu.Unlock()
	count := 0
	for _, f := range k.fakes {
		if f.Role == appServerFlavors[h].role {
			count++
		}
	}
	return count
}

func (s *AppServer) Prompted(conversation string) ServerSubmission {
	s.t.Helper()
	var submitted ServerSubmission
	s.call(methodPrompted, serverThreadParams{ThreadID: conversation}, &submitted)
	return submitted
}

func (s *AppServer) Reply(conversation, text string) {
	s.t.Helper()
	s.call(methodReply, serverThreadParams{ThreadID: conversation, Text: text}, nil)
}

// ReplyWhileAWorkerWaits ends the conversation's own run with an answer while a worker under it waits on a person,
// so its tree stays waiting.
func (s *AppServer) ReplyWhileAWorkerWaits(conversation, text string) {
	s.t.Helper()
	s.call(methodReplyWorkerWaits, serverThreadParams{ThreadID: conversation, Text: text}, nil)
}

func (s *AppServer) SignIn(provider string) {
	s.t.Helper()
	s.call(methodSignIn, serverThreadParams{Text: provider}, nil)
}

func (s *AppServer) Fail(conversation, message string) {
	s.t.Helper()
	s.call(methodFailRun, serverThreadParams{ThreadID: conversation, Text: message}, nil)
}

// AskApproval makes a call of the conversation wait for a person, and returns the key approval/resolve answers it by.
func (s *AppServer) AskApproval(conversation string) string {
	s.t.Helper()
	var approval string
	s.call(methodAskApproval, serverThreadParams{ThreadID: conversation}, &approval)
	return approval
}

func (s *AppServer) Work(conversation string) {
	s.t.Helper()
	s.call(methodWork, serverThreadParams{ThreadID: conversation}, nil)
}

// LoseNextSubmit makes the server admit the conversation's next new input without replying or reporting it working:
// it drops attn's connections and answers attn's next initialize only once the run ends.
func (s *AppServer) LoseNextSubmit(conversation string) {
	s.t.Helper()
	s.call(methodLoseNextSubmit, serverThreadParams{ThreadID: conversation}, nil)
}

// QueueFromTile submits text as the conversation's tile does while a run works: from the person at the tile, without steer, so it waits in the conversation's queue.
func (s *AppServer) QueueFromTile(conversation, text string) {
	s.t.Helper()
	s.call(methodQueueFromTile, serverThreadParams{ThreadID: conversation, Text: text}, nil)
}

// RefuseNextStart makes the next conversation/start of a conversation the server does not hold fail with the error tag.
func (s *AppServer) RefuseNextStart(tag string) {
	s.t.Helper()
	s.call(methodRefuseNextStart, map[string]string{"code": tag}, nil)
}

// RefuseNextSubmit makes the conversation's next new conversation/submit fail with the error tag, admitting nothing.
func (s *AppServer) RefuseNextSubmit(conversation, tag string) {
	s.t.Helper()
	s.call(methodRefuseNextSubmit, serverThreadParams{ThreadID: conversation, Outcome: tag}, nil)
}

func (s *AppServer) Submissions(conversation string) int {
	s.t.Helper()
	var admitted int
	s.call(methodSubmissions, serverThreadParams{ThreadID: conversation}, &admitted)
	return admitted
}

// Compactions counts the conversation's compactions, and the conversation/compact calls that arrived while a run worked.
func (s *AppServer) Compactions(conversation string) (compacted, askedDuringARun int) {
	s.t.Helper()
	var counts []int
	s.call(methodCompactions, serverThreadParams{ThreadID: conversation}, &counts)
	return counts[0], counts[1]
}

// AnswerNextCompaction makes the conversation's next conversation/compact end with this outcome instead of compacted.
func (s *AppServer) AnswerNextCompaction(conversation string, answer ServerCompaction) {
	s.t.Helper()
	s.call(methodAnswerCompact, serverThreadParams{ThreadID: conversation, Outcome: answer.Outcome, Text: answer.Message}, nil)
}

func (s *AppServer) AwaitInterrupted(conversation string) {
	s.t.Helper()
	s.call(methodAwaitInterrupt, serverThreadParams{ThreadID: conversation}, nil)
}

func (s *AppServer) Started(conversation string) ServerConversation {
	s.t.Helper()
	var started ServerConversation
	s.call(methodServerStarted, serverThreadParams{ThreadID: conversation}, &started)
	return started
}

func (s *AppServer) RunTool(conversation, command string) string {
	s.t.Helper()
	var ran promptedResult
	s.call(methodRunTool, serverThreadParams{ThreadID: conversation, Text: command}, &ran)
	return ran.Text
}

func (s *AppServer) Env() []string { return s.fake.Env }

// AwaitStopped ends the server's idle grace, so a server that holds no connection exits now instead of after the real server's 30 s, and waits for it to exit.
func (s *AppServer) AwaitStopped() {
	s.t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), HangGuard)
	defer cancel()
	_ = s.fake.peer.call(ctx, methodEndIdleGrace, nil, nil)
	select {
	case <-s.fake.peer.done:
	case <-time.After(HangGuard):
		s.t.Fatalf("%s server (pid %d) still runs %s after nothing needs it", s.flavor.harness, s.fake.Pid, HangGuard)
	}
}

func (s *AppServer) call(method string, params, result any) {
	s.t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), HangGuard)
	defer cancel()
	if err := s.fake.peer.call(ctx, method, params, result); err != nil {
		s.t.Fatalf("%s server %s: %v", s.flavor.harness, method, err)
	}
}

func appServerHome(dir string, h Harness) string {
	return filepath.Join(dir, appServerFlavors[h].homeDir)
}

func targetAvailable(id, cwd string) bool {
	if id == "" {
		return true
	}
	for _, t := range ServerTargets(cwd) {
		if t.ID == id {
			return t.Available
		}
	}
	return false
}

func (s *AppServer) ControlCounts() (initializes, watches int) {
	s.t.Helper()
	var counts []int
	s.call("control-counts", nil, &counts)
	return counts[0], counts[1]
}

func (s *AppServer) PID() int { return s.fake.Pid }

func (f appServerFlavor) connect(ctx context.Context, socket string) (*effectrpc.Client, error) {
	c, err := effectrpc.Dial(ctx, socket, string(f.harness))
	if err != nil {
		return nil, err
	}
	var hello effectrpc.ServerInfo
	if err := c.Call(ctx, "initialize", map[string]any{"client": string(f.harness) + "-tui", "version": "fake", "protocol": serverProtocol}, &hello); err != nil {
		c.Close()
		return nil, err
	}
	return c, nil
}
