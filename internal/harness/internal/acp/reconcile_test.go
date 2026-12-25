package acp

import (
	"context"
	"encoding/json"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

type reconcileACPLife struct{ ctx context.Context }

func (l reconcileACPLife) Context() context.Context { return l.ctx }
func (l reconcileACPLife) Go(string, func()) bool   { return true }
func (l reconcileACPLife) Do(string, func()) bool   { return true }
func (l reconcileACPLife) Hold(string) (func(), bool) {
	return func() {}, true
}

type reconcileACPSessions struct {
	harness.HostSessions
	mu           sync.Mutex
	version      int
	instructions string
}

func (s *reconcileACPSessions) Get(id harness.SessionID) *protocol.Session {
	return &protocol.Session{ID: id, Directory: "/work"}
}
func (s *reconcileACPSessions) RefuseStart(harness.SessionID) error { return nil }

func (s *reconcileACPSessions) Instructions(harness.SessionID, bool, string, string) (string, int) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.instructions, s.version
}
func (s *reconcileACPSessions) BotChatShows(harness.SessionID) string { return "" }
func (s *reconcileACPSessions) InstructionsVersion(harness.SessionID, string) int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.version
}
func (s *reconcileACPSessions) set(version int, text string) {
	s.mu.Lock()
	s.version = version
	s.instructions = text
	s.mu.Unlock()
}

type reconcileACPHost struct {
	harness.Host
	life     reconcileACPLife
	clock    *stepclock.Clock
	sessions *reconcileACPSessions
}

func (h *reconcileACPHost) Life() harness.Life             { return h.life }
func (h *reconcileACPHost) Clock() harness.Clock           { return h.clock }
func (h *reconcileACPHost) Sessions() harness.HostSessions { return h.sessions }
func (h *reconcileACPHost) Events() harness.Events         { return bgTestEvents{} }
func (h *reconcileACPHost) Logf(string, ...any)            {}
func (h *reconcileACPHost) Setting(s *setting.Setting) string {
	if s == setting.ChatAgentsEnabled {
		return "true"
	}
	return ""
}
func (h *reconcileACPHost) ChatTools(harness.SessionID, string) (harness.AgentTools, bool) {
	return harness.AgentTools{}, false
}
func (h *reconcileACPHost) PluginMCPServers() []harness.MCPServer { return nil }

func TestACPInSessionInstructionsDriftAndClearReconcile(t *testing.T) {
	capOn := func() *json.RawMessage {
		raw := json.RawMessage("{}")
		return &raw
	}
	cases := []struct {
		name             string
		initCaps         acpconn.AgentCapabilities
		instructionsMeta []string
		wantMethod       string
		checkRestart     bool
	}{
		{
			name: "systemPrompt-capability-with-resume-restarts-on-drift-and-clear",
			initCaps: acpconn.AgentCapabilities{
				LoadSession: true,
				SessionCapabilities: acpconn.SessionCapabilities{
					Resume:       capOn(),
					SystemPrompt: capOn(),
				},
			},
			wantMethod:   acpconn.MethodSessionResume,
			checkRestart: true,
		},
		{
			name: "instructionsMeta-with-loadSession-restarts-on-drift-and-clear",
			initCaps: acpconn.AgentCapabilities{
				LoadSession: true,
			},
			instructionsMeta: []string{"antigravity", "systemPrompt", "append"},
			wantMethod:       acpconn.MethodSessionLoad,
			checkRestart:     true,
		},
		{
			name: "systemPrompt-without-resume-or-load-falls-back-to-prompt-and-reinjects-after-compaction",
			initCaps: acpconn.AgentCapabilities{
				SessionCapabilities: acpconn.SessionCapabilities{
					SystemPrompt: capOn(),
				},
			},
			checkRestart: false,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			ctx, cancel := context.WithCancel(context.Background())
			t.Cleanup(cancel)

			dir := t.TempDir()
			log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { log.Close() })

			hosts := harnesshost.New(harnesshost.Config{DataRoot: dir, DaemonInstanceID: "test"})
			hh, err := hosts.Find("inc-1")
			if err != nil {
				t.Fatal(err)
			}

			sessions := &reconcileACPSessions{version: 1, instructions: "Initial v1 instructions."}
			host := &reconcileACPHost{
				life:     reconcileACPLife{ctx: ctx},
				clock:    stepclock.New(),
				sessions: sessions,
			}
			def := chatdef.Definition{
				Protocol:         chatdef.ACP,
				Harness:          harness.Harness{ID: "test-acp", DisplayName: "Test ACP"},
				InstructionsMeta: tc.instructionsMeta,
			}
			var currentHandler *handler
			h := &Harness{def: def, host: host}
			h.Harness = chat.New(def, host, chat.Deps{
				Hosts: func() (*harnesshost.Hosts, error) { return hosts, nil },
				Log:   func() (*chatlog.Log, error) { return log, nil },
			}, func(c *chat.Chat) chat.Mapper {
				currentHandler = &handler{harness: h, c: c}
				return currentHandler
			})

			cl := log.Chat("s-reconcile")
			if _, held, err := cl.Hold(ctx, def.ID()); err != nil || !held {
				t.Fatalf("Hold = (%v, %v), want held", held, err)
			}
			desired := chatlog.Desired{Harness: def.ID(), InstructionsVersion: 1}
			if _, err := cl.Commit(ctx, chatlog.Batch{
				Desired: &desired,
				Journal: &chatlog.Mark{Host: "inc-1/a1"},
			}); err != nil {
				t.Fatal(err)
			}
			if _, err := h.Model(ctx, "s-reconcile", "", ""); err != nil {
				t.Fatal(err)
			}
			handler1 := currentHandler
			if handler1 == nil {
				t.Fatal("expected handler to be instantiated")
			}

			replyLine := func(rpc int64, result any) chat.Received {
				raw, err := acpconn.Result(acpconn.NumberID(rpc), result)
				if err != nil {
					t.Fatal(err)
				}
				return chat.Received{End: rpc * 10, At: rpc * 100, Line: []byte(raw)}
			}

			agent := chat.Agent{Host: hh, ID: "a1"}
			head, err := cl.Head(ctx)
			if err != nil {
				t.Fatal(err)
			}
			st1 := &chat.Step{
				Head:    head,
				Desired: head.Desired,
				Applied: head.Applied,
				Agent:   agent,
				Waiting: []chatlog.Wait{{RPC: 1, Method: acpconn.MethodInitialize}},
				Got:     []chat.Received{replyLine(1, acpconn.InitializeResult{ProtocolVersion: acpconn.ProtocolVersion, AgentCapabilities: tc.initCaps})},
			}
			handler1.agent = agent
			s1 := newStep(st1, nil)
			if err := handler1.take(s1, s1.lines[0]); err != nil {
				t.Fatal(err)
			}
			if !handler1.takesInstructionsInSession() {
				t.Fatal("takesInstructionsInSession = false, want true")
			}

			openMeta := encodeOpenMeta(sessionOpenMeta{
				Instructed:          true,
				InstructionsInSess:  true,
				InstructionsVersion: 1,
			})
			st2 := &chat.Step{
				Head:    head,
				Desired: head.Desired,
				Applied: head.Applied,
				Agent:   agent,
				Waiting: []chatlog.Wait{{RPC: 2, Method: acpconn.MethodSessionNew, Input: openMeta}},
				Got:     []chat.Received{replyLine(2, acpconn.NewSessionResult{SessionID: "sess-1"})},
			}
			s2 := newStep(st2, nil)
			if err := handler1.take(s2, s2.lines[0]); err != nil {
				t.Fatal(err)
			}
			if len(tc.instructionsMeta) > 0 {
				if s2.Applied.Instructed {
					t.Fatalf("after a session/new that carried nothing Applied = %+v, want Instructed=false", s2.Applied)
				}
				s2 = newStep(&chat.Step{
					Head:    chatlog.Head{AgentSession: "sess-1", Desired: head.Desired, Applied: head.Applied},
					Desired: head.Desired,
					Applied: head.Applied,
					Agent:   agent,
					Waiting: []chatlog.Wait{{RPC: 3, Method: tc.wantMethod, Input: openMeta}},
					Got:     []chat.Received{replyLine(3, acpconn.LoadSessionResult{})},
				}, nil)
				if err := handler1.take(s2, s2.lines[0]); err != nil {
					t.Fatal(err)
				}
			}
			if !s2.Applied.Instructed || !s2.Applied.InstructionsInSession || s2.Applied.InstructionsVersion != 1 || s2.Applied.Agent != "a1" {
				t.Fatalf("after opening the session Applied = %+v, want Instructed=true InstructionsInSession=true Version=1 Agent=a1", s2.Applied)
			}

			sessions.set(2, "Updated v2 instructions.")
			desiredV2 := chatlog.Desired{Harness: def.ID(), InstructionsVersion: 2}
			sDrift := newStep(&chat.Step{
				Head:    chatlog.Head{AgentSession: "sess-1", Desired: desiredV2, Applied: s2.Applied},
				Desired: desiredV2,
				Applied: s2.Applied,
				Agent:   agent,
			}, nil)
			planIdle, err := handler1.reconcile(sDrift, chat.Drift{Instructions: true}, false, false)
			if err != nil {
				t.Fatal(err)
			}

			if tc.checkRestart {
				if planIdle.Action != chat.RestartWhenIdle {
					t.Fatalf("idle drift plan = %+v, want RestartWhenIdle", planIdle)
				}

				background := chat.CallID(agent.ID, "bg-1")
				handler1.tail.PutCall(background, chatlog.Call{Task: "bg-1", Status: chatlog.CallRunning})
				planBusy, err := handler1.reconcile(sDrift, chat.Drift{Instructions: true, Tools: true}, true, false)
				if err != nil {
					t.Fatal(err)
				}
				if planBusy.Action != chat.Converged || sDrift.Applied != s2.Applied {
					t.Fatalf("drift plan while background work runs = %+v with Applied %+v, want the restart held and still owed", planBusy, sDrift.Applied)
				}
				handler1.tail.DeleteCall(background)
				planDone, err := handler1.reconcile(sDrift, chat.Drift{Instructions: true, Tools: true}, true, false)
				if err != nil {
					t.Fatal(err)
				}
				if planDone.Action != chat.RestartWhenIdle {
					t.Fatalf("drift plan once background work ended = %+v, want RestartWhenIdle", planDone)
				}

				rawCaps, err := json.Marshal(tc.initCaps)
				if err != nil {
					t.Fatal(err)
				}
				if _, err := cl.Commit(ctx, chatlog.Batch{State: rawCaps}); err != nil {
					t.Fatal(err)
				}
				recovered := &handler{harness: h, c: handler1.c, agent: agent}
				if err := recovered.loadCaps(ctx, "inc-1/a1"); err != nil {
					t.Fatal(err)
				}
				planRecovered, err := recovered.reconcile(sDrift, chat.Drift{Instructions: true}, false, false)
				if err != nil {
					t.Fatal(err)
				}
				if planRecovered.Action != chat.RestartWhenIdle {
					t.Fatalf("recovered handler idle drift plan = %+v, want RestartWhenIdle", planRecovered)
				}

				params, metaRaw := handler1.loadSession(sDrift, "sess-1")
				if tc.wantMethod == acpconn.MethodSessionResume {
					if params.SystemPrompt == nil || len(params.SystemPrompt.Content) != 1 || !strings.Contains(params.SystemPrompt.Content[0].Text, "Updated v2 instructions.") {
						t.Fatalf("resumed SystemPrompt = %+v, want Updated v2 instructions.", params.SystemPrompt)
					}
				} else {
					rawMeta, _ := json.Marshal(params.Meta)
					if !strings.Contains(string(rawMeta), "Updated v2 instructions.") {
						t.Fatalf("loaded Meta = %s, want Updated v2 instructions.", rawMeta)
					}
				}

				agent2 := chat.Agent{Host: hh, ID: "a2"}
				handler2 := &handler{harness: h, c: handler1.c, agent: agent2, caps: agentCaps{AgentCapabilities: tc.initCaps}}
				stResumed := &chat.Step{
					Head:    chatlog.Head{AgentSession: "sess-1", Desired: desiredV2, Applied: s2.Applied},
					Desired: desiredV2,
					Applied: s2.Applied,
					Agent:   agent2,
					Waiting: []chatlog.Wait{{RPC: 3, Method: tc.wantMethod, Input: metaRaw}},
					Got:     []chat.Received{replyLine(3, acpconn.LoadSessionResult{})},
				}
				sResumed := newStep(stResumed, nil)
				if err := handler2.take(sResumed, sResumed.lines[0]); err != nil {
					t.Fatal(err)
				}
				if !sResumed.Applied.Instructed || !sResumed.Applied.InstructionsInSession || sResumed.Applied.InstructionsVersion != 2 {
					t.Fatalf("after resume/load Applied = %+v, want Version=2 InstructionsInSession=true", sResumed.Applied)
				}

				sessions.set(3, "")
				desiredV3 := chatlog.Desired{Harness: def.ID(), InstructionsVersion: 3}
				sClear := newStep(&chat.Step{
					Head:    chatlog.Head{AgentSession: "sess-1", Desired: desiredV3, Applied: sResumed.Applied},
					Desired: desiredV3,
					Applied: sResumed.Applied,
					Agent:   agent2,
				}, nil)
				planClear, err := handler2.reconcile(sClear, chat.Drift{Instructions: true}, false, false)
				if err != nil {
					t.Fatal(err)
				}
				if planClear.Action != chat.RestartWhenIdle {
					t.Fatalf("clear drift plan = %+v, want RestartWhenIdle", planClear)
				}
				clearedParams, clearedMetaRaw := handler2.loadSession(sClear, "sess-1")
				if clearedParams.SystemPrompt != nil || clearedParams.Meta != nil {
					t.Fatalf("cleared session params = (SystemPrompt=%+v, Meta=%+v), want both nil", clearedParams.SystemPrompt, clearedParams.Meta)
				}

				agent3 := chat.Agent{Host: hh, ID: "a3"}
				handler3 := &handler{harness: h, c: handler1.c, agent: agent3, caps: agentCaps{AgentCapabilities: tc.initCaps}}
				stCleared := &chat.Step{
					Head:    chatlog.Head{AgentSession: "sess-1", Desired: desiredV3, Applied: sResumed.Applied},
					Desired: desiredV3,
					Applied: sResumed.Applied,
					Agent:   agent3,
					Waiting: []chatlog.Wait{{RPC: 4, Method: tc.wantMethod, Input: clearedMetaRaw}},
					Got:     []chat.Received{replyLine(4, acpconn.LoadSessionResult{})},
				}
				sCleared := newStep(stCleared, nil)
				if err := handler3.take(sCleared, sCleared.lines[0]); err != nil {
					t.Fatal(err)
				}
				if !sCleared.Applied.Instructed || !sCleared.Applied.InstructionsInSession || sCleared.Applied.InstructionsVersion != 3 {
					t.Fatalf("after cleared resume/load Applied = %+v, want Version=3 Instructed=true", sCleared.Applied)
				}
				sSettled := newStep(&chat.Step{
					Head:    chatlog.Head{AgentSession: "sess-1", Desired: desiredV3, Applied: sCleared.Applied},
					Desired: desiredV3,
					Applied: sCleared.Applied,
					Agent:   agent3,
				}, nil)
				planSettled, err := handler3.reconcile(sSettled, chat.Drift{}, true, false)
				if err != nil {
					t.Fatal(err)
				}
				if planSettled.Action != chat.Converged {
					t.Fatalf("after clear converged plan = %+v, want Converged", planSettled)
				}
				return
			}

			if planIdle.Action != chat.Converged {
				t.Fatalf("non-resumable idle drift plan = %+v, want Converged until next input", planIdle)
			}
			planPrompt, err := handler1.reconcile(sDrift, chat.Drift{Instructions: true}, true, false)
			if err != nil {
				t.Fatal(err)
			}
			if planPrompt.Action != chat.InjectPrompt || planPrompt.Instructions != "Updated v2 instructions." {
				t.Fatalf("non-resumable prompt drift plan = %+v, want InjectPrompt with v2 instructions", planPrompt)
			}
			afterInject := s2.Applied
			afterInject.InstructionsVersion = 2
			afterInject.InstructionsInSession = false
			sCompact := newStep(&chat.Step{
				Head:    chatlog.Head{AgentSession: "sess-1", Desired: desiredV2, Applied: afterInject},
				Desired: desiredV2,
				Applied: afterInject,
				Agent:   agent,
			}, nil)
			handler1.compactedInstructions(sCompact)
			if sCompact.Applied.Instructed {
				t.Fatal("compactedInstructions kept Instructed=true after fallback prompt injection")
			}
		})
	}
}

func TestACPSessionNewAndInjectStampVersionOfDeliveredInstructions(t *testing.T) {
	capOn := func() *json.RawMessage {
		raw := json.RawMessage("{}")
		return &raw
	}
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)

	dir := t.TempDir()
	log, err := chatlog.Open(filepath.Join(dir, "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })

	hosts := harnesshost.New(harnesshost.Config{DataRoot: dir, DaemonInstanceID: "test"})
	hh, err := hosts.Find("inc-1")
	if err != nil {
		t.Fatal(err)
	}

	def := chatdef.Codex
	sess := &reconcileACPSessions{version: 2, instructions: "Answer in rhymes."}
	host := &reconcileACPHost{life: reconcileACPLife{ctx: ctx}, clock: stepclock.New(), sessions: sess}
	var handler1 *handler
	h := &Harness{def: def, host: host}
	h.Harness = chat.New(def, host, chat.Deps{
		Hosts: func() (*harnesshost.Hosts, error) { return hosts, nil },
		Log:   func() (*chatlog.Log, error) { return log, nil },
	}, func(c *chat.Chat) chat.Mapper {
		handler1 = &handler{harness: h, c: c}
		return handler1
	})
	cl := log.Chat("s-toctou")
	if _, held, err := cl.Hold(ctx, def.ID()); err != nil || !held {
		t.Fatalf("Hold: held=%v err=%v", held, err)
	}
	staleDesired := chatlog.Desired{Harness: def.ID(), InstructionsVersion: 1}
	if _, err := cl.Commit(ctx, chatlog.Batch{
		Desired: &staleDesired,
		Journal: &chatlog.Mark{Host: "inc-1/a1"},
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := h.Model(ctx, "s-toctou", "", ""); err != nil {
		t.Fatal(err)
	}

	agent := chat.Agent{Host: hh, ID: "a1"}
	caps := acpconn.AgentCapabilities{
		SessionCapabilities: acpconn.SessionCapabilities{SystemPrompt: capOn()},
	}
	handler1.agent = agent
	handler1.caps = agentCaps{AgentCapabilities: caps}

	sNew := newStep(&chat.Step{Head: chatlog.Head{Desired: staleDesired}, Desired: staleDesired, Agent: agent}, nil)
	params, openMetaRaw := handler1.newSession(sNew)
	if params.SystemPrompt == nil || len(params.SystemPrompt.Content) != 1 || params.SystemPrompt.Content[0].Text != "Answer in rhymes." {
		t.Fatalf("session/new SystemPrompt = %+v, want v2 instructions", params.SystemPrompt)
	}
	replyRaw, err := acpconn.Result(acpconn.NumberID(1), acpconn.NewSessionResult{SessionID: "sess-1"})
	if err != nil {
		t.Fatal(err)
	}
	stOpened := &chat.Step{
		Head:    chatlog.Head{Desired: staleDesired},
		Desired: staleDesired,
		Agent:   agent,
		Waiting: []chatlog.Wait{{RPC: 1, Method: acpconn.MethodSessionNew, Input: openMetaRaw}},
		Got:     []chat.Received{{End: 1, At: 1, Line: []byte(replyRaw)}},
	}
	sOpened := newStep(stOpened, nil)
	if err := handler1.take(sOpened, sOpened.lines[0]); err != nil {
		t.Fatal(err)
	}
	if sOpened.Applied.InstructionsVersion != 2 || !sOpened.Applied.Instructed {
		t.Fatalf("after session/new Applied = %+v, want InstructionsVersion=2 Instructed=true", sOpened.Applied)
	}
	desiredV2 := chatlog.Desired{Harness: def.ID(), InstructionsVersion: 2}
	sNext := newStep(&chat.Step{
		Head:    chatlog.Head{AgentSession: "sess-1", Desired: desiredV2, Applied: sOpened.Applied},
		Desired: desiredV2,
		Applied: sOpened.Applied,
		Agent:   agent,
	}, nil)
	plan, err := handler1.reconcile(sNext, chat.Drift{Instructions: desiredV2.InstructionsVersion != sOpened.Applied.InstructionsVersion}, true, false)
	if err != nil {
		t.Fatal(err)
	}
	if plan.Action != chat.Converged {
		t.Fatalf("after Desired catches up to v2, reconcile plan = %+v, want Converged without resending", plan)
	}

	promptOnly := &handler{harness: h, c: handler1.c, agent: agent}
	sInject := newStep(&chat.Step{
		Head:    chatlog.Head{AgentSession: "sess-1", Desired: staleDesired},
		Desired: staleDesired,
		Agent:   agent,
	}, nil)
	injectPlan, err := promptOnly.reconcile(sInject, chat.Drift{Instructions: true}, true, false)
	if err != nil {
		t.Fatal(err)
	}
	if injectPlan.Action != chat.InjectPrompt || injectPlan.Instructions != "Answer in rhymes." || injectPlan.InstructionsVersion != 2 {
		t.Fatalf("prompt-only reconcile with stale Desired = %+v, want InjectPrompt at version 2", injectPlan)
	}
	if err := promptOnly.sendInput(sInject, chatlog.Input{ID: "in-1", Text: "hello"}, injectPlan, ""); err != nil {
		t.Fatal(err)
	}
	if !sInject.Applied.Instructed || sInject.Applied.InstructionsVersion != 2 || sInject.Applied.InstructionsInSession {
		t.Fatalf("prompt-only sendInput with stale Desired set Applied = %+v, want Instructed=true InstructionsVersion=2 InstructionsInSession=false", sInject.Applied)
	}
}
