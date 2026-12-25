// Command chatdaemon is Go's part in the plays of rust/attn-chats: the chats of every harness, in a daemon of which each
// other part is a stand-in. tests/play/daemon.rs is the same daemon with the chats in Rust.
package main

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"os/signal"
	"slices"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtin"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/transcript"
)

type run struct {
	Output string
	Err    string
}

// world is what the daemon's other parts answer.
type world struct {
	Agent, Dir, State, Executable string
	Settings, Secrets             map[string]string
	Instructions                  string
	InstructionsVersion           int
	Tools                         bool
	Plugins                       []harness.MCPServer
	LoginEnv                      []string
	Binaries                      map[string]run
	Rules                         []protocol.ApprovalRule
	BotNotes                      []string
	Bot                           *string
	RefusesStart                  string
}

type config struct {
	Socket, Data, Log, Host, Session string
	World                            world
}

type order struct {
	ID      int
	Do      string
	Harness harness.ID
	World   *world

	Input, Text, Voice, Turn, Ask, Shown string
	AfterTurn, PendingApproval, InTurn   bool
	From                                 *protocol.ChatFrom
	Ring                                 *protocol.InboxRingRecord
	Pictures                             []protocol.SessionPlacePicture

	Reason, Conversation, Model, Effort string
	Yolo, AutoApprove, KeepsFailedStart bool

	Request, Call, Choice, Mode, Key, Kind, Cursor, Flow, Released string
	Target                                                         *protocol.ChatStopTarget
	Patterns                                                       []string
	To                                                             harness.Choice
	Refresh, Cancel, Forward                                       bool
	Exited                                                         *bool
	From2                                                          *int `json:"rowsFrom"`
	RowsTo                                                         *int
	Limit                                                          *int
	Work                                                           *string
	Waiting                                                        bool
	Position                                                       int64
	Subject                                                        json.RawMessage
	Module, Screen                                                 string
	Later                                                          bool
}

type life struct {
	ctx  context.Context
	end  context.CancelFunc
	work sync.WaitGroup
}

func (l *life) Go(_ string, fn func()) bool {
	if l.ctx.Err() != nil {
		return false
	}
	l.work.Go(fn)
	return true
}

func (l *life) Do(_ string, fn func()) bool { fn(); return true }

func (l *life) Hold(string) (func(), bool) { return func() {}, true }

func (l *life) Context() context.Context { return l.ctx }

type daemon struct {
	harness.Host
	cfg   config
	life  *life
	conn  net.Conn
	said  sync.Mutex
	mu    sync.Mutex
	world world
	crons map[string]func(context.Context) error
}

func main() {
	raw, err := os.ReadFile(os.Getenv("ATTN_PLAY"))
	check(err)
	ctx, end := context.WithCancel(context.Background())
	d := &daemon{life: &life{ctx: ctx, end: end}, crons: map[string]func(context.Context) error{}}
	check(json.Unmarshal(raw, &d.cfg))
	d.world = d.cfg.World
	stepclock.Process().Now()
	d.conn, err = net.Dial("unix", d.cfg.Socket)
	check(err)
	d.print(map[string]any{"daemon": os.Getpid()})
	hosts := harnesshost.New(harnesshost.Config{DataRoot: d.cfg.Data, DaemonInstanceID: "play", Artifact: ptyhost.Artifact{ID: "play", Path: d.cfg.Host}})
	log, err := chatlog.Open(d.cfg.Log)
	check(err)
	all := map[harness.ID]harness.ChatAdapter{}
	for _, h := range builtin.All(func(string) harness.Host { return d }, builtin.Chats{
		Hosts: func() (*harnesshost.Hosts, error) { return hosts, nil },
		Log:   func() (*chatlog.Log, error) { return log, nil },
	}) {
		all[h.ID] = h.Chat
	}
	stops := make(chan os.Signal, 1)
	signal.Notify(stops, syscall.SIGTERM)
	go func() {
		<-stops
		d.life.end()
		d.print(map[string]any{"stopping": true})
		d.life.work.Wait()
		os.Exit(0)
	}()
	orders := bufio.NewScanner(d.conn)
	orders.Buffer(nil, 1<<26)
	for orders.Scan() {
		var o order
		check(json.Unmarshal(orders.Bytes(), &o))
		d.life.work.Add(1)
		answer := func() {
			defer d.life.work.Done()
			gives, err := d.do(all, log, &o)
			said := map[string]any{"answer": o.ID, "gives": gives}
			if err != nil {
				said["gives"], said["err"] = nil, err.Error()
			}
			d.print(said)
		}
		if o.Later {
			go answer()
		} else {
			answer()
		}
	}
	check(orders.Err())
}

func check(err error) {
	if err != nil {
		panic(err)
	}
}

func (d *daemon) print(v any) {
	line, err := json.Marshal(v)
	check(err)
	d.said.Lock()
	defer d.said.Unlock()
	_, _ = d.conn.Write(append(line, '\n'))
}

func (d *daemon) say(what ...any) { d.print(map[string]any{"said": what}) }

func (d *daemon) now() world {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.world
}

func (d *daemon) do(all map[harness.ID]harness.ChatAdapter, log *chatlog.Log, o *order) (any, error) {
	ctx, h, id := d.life.ctx, all[o.Harness], harness.SessionID(d.cfg.Session)
	switch o.Do {
	case "put":
		d.mu.Lock()
		defer d.mu.Unlock()
		d.world = *o.World
		return nil, nil
	case "at":
		head, err := log.Chat(d.cfg.Session).Head(ctx)
		if err != nil {
			return nil, err
		}
		out, err := log.Chat(d.cfg.Session).Outbox(ctx)
		return []any{head.Position, head.Journal.Offset, len(out)}, err
	case "wait":
		_, err := log.Chat(d.cfg.Session).Wait(ctx, o.Position)
		return nil, err
	case "reap":
		for _, r := range harnesshost.ReapDataDir(d.cfg.Data) {
			if r.Err != nil {
				return nil, r.Err
			}
		}
		return nil, nil
	case "cron":
		run := d.crons[o.Kind]
		if run == nil {
			return nil, fmt.Errorf("no job %s", o.Kind)
		}
		return nil, run(ctx)
	case "start":
		return nil, h.Start(ctx)
	case "recover":
		h.Recover(ctx, harness.RecoverProcesses)
		h.Recover(ctx, harness.RecoverViews)
		h.Recover(ctx, harness.RecoverMonitors)
		return nil, nil
	case "launch":
		_, err := h.Launch(ctx, harness.LaunchRequest{Reason: harness.Reason(o.Reason), Session: id, Dir: d.now().Dir, Conversation: o.Conversation, InitialPrompt: o.Text, KeepsFailedStart: o.KeepsFailedStart,
			Options: harness.LaunchOptions{Yolo: o.Yolo, AutoApprove: o.AutoApprove, Model: o.Model, Effort: o.Effort}})
		return nil, err
	case "deliver", "compact":
		in := harness.Input{ID: o.Input, Text: o.Text, Pictures: o.Pictures, From: o.From, Ask: o.Ask, Shown: o.Shown, Ring: o.Ring, AfterTurn: o.AfterTurn, PendingApproval: o.PendingApproval, AskedInTurn: o.InTurn}
		if o.Voice != "attn" {
			in.Voice = harness.VoiceUser
		}
		in.Turn = map[string]harness.TurnUse{"steer": harness.Steer, "interrupt": harness.Interrupt}[o.Turn]
		c := h.Conversation(harness.SessionFacts{Session: id})
		custody := c.Deliver
		if o.Do == "compact" {
			custody = c.Compact
		}
		took := custody(ctx, in)
		return []any{took.Outcome, !took.At.IsZero(), took.Reason, took.TookAs, took.Uncertain}, nil
	case "canCompact":
		return nil, h.Conversation(harness.SessionFacts{Session: id}).CanCompact()
	case "end":
		h.End(ctx, harness.Ending{Session: id, Released: o.Released})
		return nil, nil
	case "interrupt":
		return nil, h.Interrupt(ctx, id, o.Request, o.Target)
	case "continue":
		return nil, h.Continue(ctx, id)
	case "userActed":
		return nil, h.UserActed(ctx, id)
	case "model":
		return h.Model(ctx, id, o.Model, o.Effort)
	case "mode":
		return nil, h.PermissionMode(ctx, id, protocol.ChatPermissionMode(o.Mode))
	case "leave":
		return nil, h.Leave(ctx, id, o.To)
	case "approve":
		return nil, h.Approve(ctx, id, o.Call, harness.Approval{Choice: harness.ApprovalChoice(o.Choice), Patterns: o.Patterns, Words: o.Text})
	case "sync":
		return nil, h.Sync(ctx, id)
	case "place":
		return h.Place(ctx, id, harness.Card{Key: o.Key, Module: o.Module, Screen: o.Screen, Subject: o.Subject, Text: o.Text})
	case "rows":
		return h.Rows(ctx, id, harness.RowsQuery{From: o.From2, To: o.RowsTo, Limit: o.Limit, Work: o.Work, Waiting: o.Waiting})
	case "timeline":
		source, err := h.Timeline(ctx, id)
		if err != nil {
			return nil, err
		}
		load, fresh, err := source(ctx)
		return []any{json.RawMessage(load), fresh}, err
	case "health":
		s := h.Health(ctx)
		return []any{s.Installation, s.Offered, s.Executable, s.Reason}, nil
	case "models":
		m, err := h.Models(ctx, "", o.Refresh)
		return []any{m.List, m.Detail}, err
	case "setting":
		h.SettingChanged(o.Key)
		return nil, nil
	}
	if gives, asked, err := d.accounts(ctx, h, o); asked {
		return gives, err
	}
	return d.read(ctx, h, id, o)
}

func (d *daemon) accounts(ctx context.Context, h harness.ChatAdapter, o *order) (gives any, asked bool, err error) {
	a, ok := h.(harness.Accounts)
	if !ok {
		return nil, false, nil
	}
	asked = true
	switch o.Do {
	case "provider":
		gives, err = a.Provider(ctx, o.Refresh)
	case "signIn":
		gives, err = a.SignIn(ctx)
	case "signInAnswer":
		gives, err = a.SignInAnswer(ctx, o.Flow, harness.SignInAnswer{Exited: o.Exited, Cancel: o.Cancel})
	case "signOut":
		gives, err = a.SignOut(ctx)
	case "install":
		gives, err = a.Install(ctx, o.Cancel)
	case "remove":
		err = a.Remove(ctx)
	default:
		asked = false
	}
	if err != nil {
		gives = nil
	}
	return gives, asked, err
}

func (d *daemon) read(ctx context.Context, h harness.ChatAdapter, id harness.SessionID, o *order) (any, error) {
	store, ref := h.Conversations(), harness.ConversationRef{Harness: o.Harness, Session: id, ID: string(id)}
	switch o.Do {
	case "check":
		a := store.Check(ctx, []harness.ConversationRef{ref})[ref]
		return []any{a.Resumable, a.Reason, a.CheckFailed, a.OutpostLost}, nil
	case "page":
		opts := transcript.PageOptions{Forward: o.Forward, Cursor: o.Cursor, Query: o.Text}
		if o.Limit != nil {
			opts.Limit = *o.Limit
		}
		return store.Page(ctx, ref, opts)
	case "lastReply":
		return store.LastReply(ctx, ref, *o.Limit)
	case "window":
		w, ok := store.Window(ctx, ref)
		return []any{w.Status, w.Messages, w.Detail, ok}, nil
	case "activity":
		return store.Activity(ctx, ref, o.Kind, o.Cursor)
	}
	return nil, fmt.Errorf("no order %s", o.Do)
}

func (d *daemon) Life() harness.Life { return d.life }

func (d *daemon) Terminals() harness.HostTerminals { return nil }

func (d *daemon) Logf(format string, args ...any) {
	d.print(map[string]any{"log": fmt.Sprintf(format, args...)})
}

func (d *daemon) Events() harness.Events            { return events{d: d} }
func (d *daemon) Setting(s *setting.Setting) string { return d.now().Settings[s.Key] }

func (d *daemon) Secret(_ context.Context, s *setting.Setting) (string, error) {
	return d.now().Secrets[s.Key], nil
}

func (d *daemon) LoginEnv() []string                       { return d.now().LoginEnv }
func (d *daemon) SpawnRoutingEnv() []string                { return []string{"ATTN_PLAYS=routing"} }
func (d *daemon) PluginMCPServers() []harness.MCPServer    { return d.now().Plugins }
func (d *daemon) Sessions() harness.HostSessions           { return sessions{d: d} }
func (d *daemon) ApprovalRules() harness.HostApprovalRules { return rules{d: d} }
func (d *daemon) DataDir() string                          { return d.cfg.Data }
func (d *daemon) DaemonSocket() string                     { return d.cfg.Data + "/attn.sock" }
func (d *daemon) Clock() harness.Clock                     { return stepclock.Process() }
func (d *daemon) InvalidateModels(id harness.ID, kind harness.Kind, profile string) {
	d.say("models", id, kind, profile)
}

func (d *daemon) ChatTools(s harness.SessionID, _ string) (harness.AgentTools, bool) {
	return harness.AgentTools{URL: "http://127.0.0.1:1/mcp/attn", Credential: "secret-" + string(s), Name: "attn", Description: "attn's tools", Instructions: "Use them."}, d.now().Tools
}

func (d *daemon) Executable(id harness.ID, kind harness.Kind, exe harness.Executable, configured string) (string, error) {
	if configured != "" {
		return configured, nil
	}
	if found := d.now().Executable; found != "" {
		return found, nil
	}
	if own := harness.OwnProgram(d.cfg.Data, id, kind, exe); exe.Own != "" {
		if _, err := os.Stat(own); err == nil {
			return own, nil
		}
	}
	return "", fmt.Errorf("no %s was found", id)
}

func (d *daemon) ExecutableHealth(id harness.ID, kind harness.Kind, exe harness.Executable, offered bool) harness.Health {
	found, err := d.Executable(id, kind, exe, "")
	if err != nil {
		return harness.Health{Installation: harness.Missing, Offered: offered, Reason: err.Error()}
	}
	return harness.Health{Installation: harness.Installed, Offered: offered, Executable: found}
}

func (d *daemon) RunBinary(_ context.Context, _ string, args ...string) ([]byte, error) {
	asked := strings.Join(args, " ")
	d.say("run", asked)
	run, ok := d.now().Binaries[asked]
	if !ok {
		return nil, fmt.Errorf("no answer to %s", asked)
	}
	if run.Err != "" {
		return []byte(run.Output), errors.New(run.Err)
	}
	return []byte(run.Output), nil
}

func (d *daemon) RegisterCron(kind string, every time.Duration, onStart bool, fn func(context.Context) error) func() {
	d.say("cron", kind, every.Milliseconds(), onStart)
	d.crons[kind] = fn
	return func() {}
}

func (d *daemon) RegisterClientCommand(string, bool, func(string, any) any)                  {}
func (d *daemon) RegisterSocketCommand(string, func(context.Context, any) protocol.Response) {}
func (d *daemon) RegisterCatalogCommand(string, command.Handler)                             {}
func (d *daemon) RegisterProfileSnapshot(harness.ProfileSnapshot) (changed func(profiles ...string)) {
	return func(...string) {}
}

type rules struct{ d *daemon }

func (r rules) InScope(harness.SessionID) ([]protocol.ApprovalRule, error) {
	return r.d.now().Rules, nil
}

func (r rules) Keep(_ context.Context, s harness.SessionID, scope protocol.ApprovalRuleScope, tool string, patterns []string) ([]protocol.ApprovalRule, error) {
	r.d.say("keep", s, scope, tool, patterns)
	r.d.mu.Lock()
	defer r.d.mu.Unlock()
	var kept []protocol.ApprovalRule
	for _, pattern := range patterns {
		kept = append(kept, protocol.ApprovalRule{ID: fmt.Sprint("rule-", len(r.d.world.Rules)+len(kept)), MadeIn: protocol.SessionID(s), Pattern: pattern, Scope: scope, Tool: tool})
	}
	r.d.world.Rules = append(slices.Clip(r.d.world.Rules), kept...)
	return kept, nil
}

type sessions struct {
	harness.HostSessions
	d *daemon
}

func (s sessions) Get(id harness.SessionID) *protocol.Session {
	if string(id) != s.d.cfg.Session {
		return nil
	}
	w := s.d.now()
	return &protocol.Session{ID: protocol.SessionID(id), Directory: w.Dir, Agent: w.Agent, Kind: harness.Chat, State: protocol.SessionState(w.State), Bot: w.Bot}
}

func (s sessions) List() []*protocol.Session {
	return []*protocol.Session{s.Get(harness.SessionID(s.d.cfg.Session))}
}

func (sessions) Remote(harness.SessionID) bool { return false }

func (s sessions) RefuseStart(harness.SessionID) error {
	if why := s.d.now().RefusesStart; why != "" {
		return errors.New(why)
	}
	return nil
}

func (s sessions) Instructions(_ harness.SessionID, tools bool, launchMap, _ string) (string, int) {
	w := s.d.now()
	if w.Instructions == "" {
		return "", w.InstructionsVersion
	}
	return fmt.Sprintf("%s\ntools: %t\n%s", w.Instructions, tools, launchMap), w.InstructionsVersion
}

func (s sessions) BotChatShows(harness.SessionID) string { return "" }
func (s sessions) InstructionsVersion(harness.SessionID, string) int {
	return s.d.now().InstructionsVersion
}

func (s sessions) BotNotes(_ context.Context, _ harness.SessionID, told harness.BotTold) ([]string, harness.BotTold) {
	return s.d.now().BotNotes, told
}

func (s sessions) BeginLaunch(id harness.SessionID, owner, _, route string) {
	s.d.say("begin", id, owner, route)
}

func (s sessions) RestoreRun(id harness.SessionID, _ string) { s.d.say("restore", id) }

type events struct{ d *daemon }

func from(r harness.Reporter) string { return string(r.Session()) + string(r.Terminal()) }

func (e events) Turn(r harness.Reporter, at time.Time, t harness.TurnEvent) {
	stop := []any{}
	if t.Stop != nil {
		stop = append(stop, t.Stop.Yielded, t.Stop.Classifies)
		if t.Stop.Left != nil {
			stop = append(stop, t.Stop.Left.Running, t.Stop.Left.PendingCron)
		}
	}
	e.d.say("turn", from(r), !at.IsZero(), t.Turn, t.Seq, t.Restated, t.Inferred, t.Status, t.Detail, stop, t.Completion, t.Said, t.Silent)
}

func (e events) Compacting(r harness.Reporter, active bool, trigger string) {
	e.d.say("compacting", from(r), active, trigger)
}

func (e events) Prompt(r harness.Reporter, at time.Time, p harness.Prompt) {
	e.d.say("prompt", from(r), !at.IsZero(), p.Text, p.Live, p.History, p.Titles)
}

func (e events) Tool(s harness.SessionID, use harness.ToolUse) error {
	e.d.say("tool", s, strings.Join(use.EditedFiles, ","), strings.Join(use.PullRequests, ","))
	return nil
}

func usage(u sessioncost.Usage) string {
	return fmt.Sprint(u.InputTokens, " ", u.OutputTokens, " ", u.CacheReadInputTokens, " ", u.CacheWrite5mInputTokens, " ", u.CacheWrite1hInputTokens, " ", u.UnclassifiedCacheWriteTokens, " ", fmt.Sprintf("%.9f", u.ReportedCostUSD))
}

func (e events) Usage(s harness.SessionID, source string, root bool, spent []sessioncost.Observation) {
	all := []any{}
	for _, o := range spent {
		all = append(all, []any{o.ObservationID, o.Model, usage(o.Usage)})
	}
	e.d.say("usage", s, source, root, all)
}

func (e events) Said(s harness.SessionID, text string)   { e.d.say("said", s, text) }
func (e events) Replied(s harness.SessionID)             { e.d.say("replied", s) }
func (e events) Named(s harness.SessionID, title string) { e.d.say("named", s, title) }

func (e events) Moved(r harness.Reporter, _ harness.Move) func(context.Context) error {
	e.d.say("moved", from(r))
	return nil
}

func (e events) Adopted(harness.Adoption) func(context.Context) error {
	e.d.say("adopted")
	return nil
}

func (e events) Compaction(s harness.SessionID, c harness.Compaction) {
	e.d.say("compaction", s, c.Input, c.Result, c.Reason, c.TurnUnknown)
}

func (e events) ModelCalled(s harness.SessionID, at time.Time, c harness.ModelCall) {
	first := int64(-1)
	if c.FirstToken != nil {
		first = c.FirstToken.Milliseconds()
	}
	e.d.say("modelCalled", s, !at.IsZero(), c.Provider, c.Model, c.Attempt, c.Answered, c.Took.Milliseconds(), first, usage(c.Usage))
}

func (e events) Returned(s harness.SessionID, id, text string, turn harness.TurnUse) {
	e.d.say("returned", s, id, text, turn)
}

func (e events) Settled(delivery string, ring protocol.InboxRingRecord, placed bool, as *protocol.PeerTurn, done func()) {
	e.d.say("settled", delivery, ring.Address, placed, as)
	done()
}

func (e events) Reach(s harness.SessionID, _ harness.Reach) { e.d.say("reach", s) }
func (e events) Reloaded(s harness.SessionID)               { e.d.say("reloaded", s) }
func (e events) Left(s harness.SessionID, to harness.Choice) {
	e.d.say("left", s, to)
}
