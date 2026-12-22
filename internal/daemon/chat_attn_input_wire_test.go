package daemon_test

import (
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const noReply = "NO_REPLY"

// rungAgent is a chat's agent that answers what attn hands it with one text.
type rungAgent struct {
	harness fakeagent.Harness
	// expects readies an idle agent for what attn hands it next, and returns what makes it answer once it has it.
	expects func(t *testing.T, w *world, app *testworld.Peer, session, answer string) func()
	// says has the agent answer the person's words with one text.
	says func(t *testing.T, w *world, app *testworld.Peer, session, answer string)
}

func rungAgents() []rungAgent {
	request := 0
	send := func(t *testing.T, app *testworld.Peer, session, words string) {
		request++
		sendToChat(t, app, session, "rung-"+strconv.Itoa(request), words)
	}
	return []rungAgent{
		{
			harness: fakeagent.Claude,
			expects: func(_ *testing.T, w *world, _ *testworld.Peer, _, answer string) func() {
				return func() { w.HeadlessTask().Answer(answer) }
			},
			says: func(t *testing.T, w *world, app *testworld.Peer, session, answer string) {
				send(t, app, session, "and now?")
				w.HeadlessTask().Answer(answer)
			},
		},
		{
			harness: fakeagent.Codex,
			expects: func(t *testing.T, w *world, app *testworld.Peer, session, answer string) func() {
				mark := len(app.Log())
				send(t, app, session, "noted say "+strconv.Quote(answer))
				w.AwaitACPRead(acpPrompt)
				turnEnded(app, session, mark)
				return func() { w.AwaitACPRead(acpPrompt) }
			},
			says: func(t *testing.T, w *world, app *testworld.Peer, session, answer string) {
				send(t, app, session, "say "+strconv.Quote(answer))
				w.AwaitACPRead(acpPrompt)
			},
		},
	}
}

func chatAtRest(t *testing.T, w *world, app *testworld.Peer, h fakeagent.Harness) string {
	t.Helper()
	session := acpChat(t, w, app, h, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	return session
}

func attnRows(rows []chatRow) []chatRow {
	return slices.DeleteFunc(slices.Clone(rows), func(r chatRow) bool { return r.Tag != "attn" })
}

func TestWhatAttnHandsAChatShowsWhereItCameFromAndNeverAsThePersonsMessage(t *testing.T) {
	for _, agent := range rungAgents() {
		t.Run(string(agent.harness), func(t *testing.T) {
			w := newWorld(t, agent.harness)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session := chatAtRest(t, w, app, agent.harness)
			answered := agent.expects(t, w, app, session, "On it.")
			screen := watchChat(t, app, session, "screen-1", nil)
			screen.awaitState(statusIs(protocol.ChatStatusIdle))
			users := countRows(screen.rows, "user")

			mark := len(app.Log())
			sendAgentMessage(t, cli, "lead", session, "the build is red")
			answered()
			turnEnded(app, session, mark)
			screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "On it." })
			lines := attnRows(screen.rows)
			if len(lines) != 1 || countRows(screen.rows, "user") != users {
				t.Fatalf("the chat's rows are %q, want one line for what attn handed it and no message of the person's", cardTexts(screen.rows))
			}
			from := lines[0].Source
			if from.Kind != protocol.ChatFromKindSession || from.Name != "lead" || protocol.Deref(from.Session) != "lead" || protocol.Deref(from.ID) != "lead" {
				t.Fatalf("the line says it came from %+v, want the session lead", from)
			}
			if !strings.Contains(lines[0].Text, "unread items in your attn inbox") || lines[0].At == 0 {
				t.Fatalf("the line holds %q at %d, want the text the agent was given and its time", lines[0].Text, lines[0].At)
			}
		})
	}
}

func TestTheLineNamesTheSeedOrTheAskThatRang(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "planter")
	setSetting(t, app, "asks_enabled", "true")
	session := chatAtRest(t, w, app, fakeagent.Claude)
	screen := watchChat(t, app, session, "screen-1", nil)
	seed := plantSeedAs(t, cli, "planter", "Discount field")
	gardenNudgeWatch(t, cli, session, seed, false)

	mark := len(app.Log())
	gardenNudgeNote(t, cli, "planter", seed, "it is in", true)
	w.HeadlessTask().Answer("Read.")
	turnEnded(app, session, mark)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" })
	if from := attnRows(screen.rows)[0].Source; from.Kind != protocol.ChatFromKindSeed || from.Name != "Discount field" || protocol.Deref(from.ID) != seed {
		t.Fatalf("after a note on the seed the line says it came from %+v, want the seed %s", from, seed)
	}
	readInbox(t, cli, session, 0)

	asked, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\nWhich cache?\n- [ ] Postgres\n- [ ] Redis\nDefault: Postgres after 2h\n:::\n", "The cache", w.Path("shop"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	mark = len(app.Log())
	w.advance(3 * time.Hour)
	w.HeadlessTask().Answer("Understood.")
	turnEnded(app, session, mark)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "Understood." })
	lines := attnRows(screen.rows)
	if from := lines[len(lines)-1].Source; from.Kind != protocol.ChatFromKindAsk || from.Name != "The cache" || protocol.Deref(from.ID) != asked.ID {
		t.Fatalf("after the ask fell to its default the line says it came from %+v, want the ask %s", from, asked.ID)
	}
}

func TestAChatIsTitledFromThePersonsFirstWordsAndNotFromWhatAttnHandedIt(t *testing.T) {
	w := newTitlingWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session := chatAtRest(t, w, app, fakeagent.Claude)
	mark := len(app.Log())
	sendAgentMessage(t, cli, "lead", session, "the build is red")
	w.HeadlessTask().Answer("On it.")
	turnEnded(app, session, mark)

	const words = "the login form rejects valid passwords"
	sendToChat(t, app, session, "words-1", words)
	for range 2 {
		task := w.HeadlessTask()
		if strings.Contains(task.Prompt, "attn inbox") {
			t.Fatalf("a title was asked for from what attn handed the chat: %q", task.Prompt)
		}
		if task.Prompt == words {
			task.Answer("Looking.")
		} else {
			task.Answer("Fix login flow")
		}
	}
	awaitLabel(app, session, "Fix login flow")
}

func TestARunAttnStartedThatEndsWithNoReplyShowsNothingAndTheSameTextShowsInARunThePersonStarted(t *testing.T) {
	for _, agent := range rungAgents() {
		for name, silence := range map[string]string{"the text": noReply, "the text and a line end": noReply + "\n", "no words": ""} {
			t.Run(string(agent.harness)+"/"+name, func(t *testing.T) {
				w := newWorld(t, agent.harness)
				app, cli := w.App(), w.Client()
				registerSessions(t, w, cli, "lead")
				session := chatAtRest(t, w, app, agent.harness)
				answered := agent.expects(t, w, app, session, silence)
				screen := watchChat(t, app, session, "screen-1", nil)
				screen.awaitState(statusIs(protocol.ChatStatusIdle))
				before := cardTexts(screen.rows)

				mark := len(app.Log())
				sendAgentMessage(t, cli, "lead", session, "the build is red")
				working := screen.awaitState(statusIs(protocol.ChatStatusWorking))
				if !protocol.Deref(working.Silent) || working.StopTarget == nil {
					t.Fatalf("while the run has said nothing the chat's state is %+v, want it working, silent and with a run to stop", working)
				}
				if got := cardTexts(screen.rows); !slices.Equal(got, before) {
					t.Fatalf("while the run works the chat shows %q, want only %q", got, before)
				}
				answered()
				turnEnded(app, session, mark)
				screen.awaitState(statusIs(protocol.ChatStatusIdle))
				if got := cardTexts(screen.rows); !slices.Equal(got, before) {
					t.Fatalf("after the silent run the chat shows %q, want only %q", got, before)
				}
				if got := cardTexts(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows); !slices.Equal(got, before) {
					t.Fatalf("after the silent run a page of the chat holds %q, want only %q", got, before)
				}
				read, err := cli.SessionTranscript(session, "")
				if err != nil {
					t.Fatalf("read the chat's transcript: %v", err)
				}
				if kept := transcriptTexts(read.Events); !slices.ContainsFunc(kept, func(e string) bool { return strings.HasPrefix(e, "attn: ") }) || silence != "" && !slices.ContainsFunc(kept, func(e string) bool { return strings.HasPrefix(e, "assistant: "+noReply) }) {
					t.Fatalf("the transcript holds %q, want what attn handed the agent and what it answered", kept)
				}
				if silence == "" {
					return
				}

				agent.says(t, w, app, session, silence)
				screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && strings.TrimSpace(r.Text) == noReply })
			})
		}
	}
}

func TestARunAttnStartedShowsFromItsFirstWordThatIsNoSilenceAndACallThatWaitsShowsAtOnce(t *testing.T) {
	t.Run("words", func(t *testing.T) {
		w := newWorld(t, fakeagent.Codex)
		app, cli := w.App(), w.Client()
		registerSessions(t, w, cli, "lead")
		session := chatAtRest(t, w, app, fakeagent.Codex)
		held, release := acpChatFake(fakeagent.Codex).held(t)
		mark := sendToChat(t, app, session, "words-1", "noted "+held)
		turnEnded(app, session, mark)
		screen := watchChat(t, app, session, "screen-1", nil)

		mark = len(app.Log())
		sendAgentMessage(t, cli, "lead", session, "the build is red")
		screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "before the gate" })
		if len(attnRows(screen.rows)) != 1 || protocol.Deref(screen.state().Silent) {
			t.Fatalf("once the run said something the chat shows %q with the state %+v, want the line of what attn handed it and no silence", cardTexts(screen.rows), screen.state())
		}
		release()
		turnEnded(app, session, mark)
	})
	for _, fake := range approvalFakes() {
		t.Run("a call of "+fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session, screen := approvingChat(t, w, app, fake)
			if fake.harness != fakeagent.Claude {
				turnEnded(app, session, sendToChat(t, app, session, "words-1", "noted ask rm -rf build"))
				w.AwaitACPRead(fake.prompt)
			}
			sendAgentMessage(t, cli, "lead", session, "the build is red")
			if fake.harness == fakeagent.Claude {
				w.HeadlessTask().AskToUse(fakeagent.ToolAsk{Name: "Bash", Input: map[string]any{"command": "rm -rf build"}})
			}
			waiting := screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" && r.Approval != nil && r.Approval.State == "waiting" })
			if len(attnRows(screen.rows)) != 0 {
				t.Fatalf("with a call that waits and no word said the chat shows %q, want the call alone", cardTexts(screen.rows))
			}
			if r := approve(t, app, session, waiting.ID, "approve-1", "now", ""); !r.Success {
				t.Fatalf("approve: %s", protocol.Deref(r.Error))
			}
			if !fake.heard(t, w).allowed {
				t.Fatal("the agent did not hear the approval")
			}
			screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text != "noted" })
			if len(attnRows(screen.rows)) != 1 {
				t.Fatalf("after the run's first words the chat shows %q, want the line of what attn handed it", cardTexts(screen.rows))
			}
		})
	}
}

func TestModulesCardPlacedInARunThatEndsWithNoReplyStillShows(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "modules_enabled", "true")
	registerSessions(t, w, cli, "lead")
	session := chatAtRest(t, w, app, fakeagent.Claude)
	notesModule(t, cli, session)
	screen := watchChat(t, app, session, "screen-1", nil)

	mark := len(app.Log())
	sendAgentMessage(t, cli, "lead", session, "the build is red")
	task := w.HeadlessTask()
	if _, err := placeCard(cli, session, "notes/pinned", "", "The build is red"); err != nil {
		t.Fatalf("chat place: %v", err)
	}
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "card" })
	task.Answer(noReply)
	turnEnded(app, session, mark)
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	want := []string{"card: The build is red"}
	if got := cardTexts(screen.rows); !slices.Equal(got, want) {
		t.Fatalf("after the silent run the chat shows %q, want %q", got, want)
	}
	if got := cardTexts(watchChat(t, app, session, "screen-2", nil).opened()); !slices.Equal(got, want) {
		t.Fatalf("opened after the silent run the chat shows %q, want %q", got, want)
	}
}

func TestABotsRunWithNoReplyMarksNothingAndRingsNoPhone(t *testing.T) {
	for _, agent := range rungAgents() {
		for _, flow := range phonePushFlows {
			t.Run(string(agent.harness)+"/"+flow.name, func(t *testing.T) {
				w, app, cli, phone := phonePushWorldRunning(t, flow.queue, flow.quiet, pairHybrid, agent.harness)
				turnBotsOn(t, app)
				setSetting(t, app, "new_chat_harness", string(agent.harness))
				made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
				session := string(made.SessionID)
				resting := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
				answered := agent.expects(t, w, app, session, noReply)
				if agent.harness == fakeagent.Codex {
					phone.expect("waiting", "noted")
					owed := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
					resting = settleFromApp(app, owed)
					phone.expectClear(app.SelectedProfile(), "s:"+session)
				}

				silentRun := func(owed bool, news string) {
					t.Helper()
					sendAgentMessage(t, cli, "reviewer", session, news)
					answered()
					working := testworld.AwaitStateAfter(app, resting, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
					resting = testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
					if resting.State != protocol.SessionStateIdle || protocol.Deref(resting.TurnOwed) != owed {
						t.Fatalf("a run with no reply left the bot's chat %s with owed=%v, want it idle with owed=%v", resting.State, protocol.Deref(resting.TurnOwed), owed)
					}
					readInbox(t, cli, session, 0)
				}
				silentRun(false, "the review is in")

				agent.says(t, w, app, session, "Paid the rent.")
				phone.expect("waiting", "Paid the rent.")
				resting = testworld.AwaitStateAfter(app, resting, func(s protocol.Session) bool {
					return s.State == protocol.SessionStateIdle && protocol.Deref(s.TurnOwed)
				})
				silentRun(true, "the second review is in")
				if line := protocol.Deref(runBot[protocol.BotListResult](t, cli, "bot ls", command.BotLsArgs{}).Bots[0].LastLine); line != "Paid the rent." {
					t.Fatalf("after a silent run the bot's row reads %q, want its last reply", line)
				}
				agent.says(t, w, app, session, "And the water.")
				phone.expectLoud("waiting", "And the water.")
			})
		}
	}
}

func TestWhatAttnHandsAWorkingChatReachesItsAgentAsOnePromptAndKeepsALineEach(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead", "reviewer")
	fake := acpChatFake(fakeagent.Codex)
	session := fake.idle(t, w, app)
	held, release := fake.held(t)
	mark := sendToChat(t, app, session, "words-1", strings.Replace(held, "gate", "deaf", 1))
	fake.prompted(t, w, session)
	screen := watchChat(t, app, session, "screen-1", nil)
	sent := []struct{ from, body string }{{"lead", "the build is red"}, {"reviewer", "the review is in"}}
	for i, m := range sent {
		if r := sendPeerMessage(t, cli, m.from, session, m.body, "steer"); r.Status == protocol.AgentMsgStatusRefused {
			t.Fatalf("a steer to the working chat was refused: %s", r.Detail)
		}
		screen.awaitState(func(s protocol.ChatState) bool { return len(s.Inbox) == i+1 })
	}
	for i, waiting := range screen.state().Inbox {
		if waiting.From == nil || waiting.From.Name != sent[i].from {
			t.Fatalf("waiting input %d says it came from %+v, want %s", i, waiting.From, sent[i].from)
		}
	}
	release()
	prompt := w.AwaitACPRead(acpPrompt).Text
	if !strings.Contains(prompt, sent[0].body) || !strings.Contains(prompt, sent[1].body) {
		t.Fatalf("after its run the agent was given %q, want both messages in one prompt", prompt)
	}
	turnEnded(app, session, mark)
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	lines := attnRows(screen.rows)
	if len(lines) != 2 {
		t.Fatalf("the chat shows %q, want a line for each message", cardTexts(screen.rows))
	}
	for i, line := range lines {
		if line.Source.Name != sent[i].from || !strings.Contains(line.Text, sent[i].body) || strings.Contains(line.Text, sent[1-i].body) {
			t.Fatalf("line %d comes from %q and holds %q, want %s's message alone", i, line.Source.Name, line.Text, sent[i].from)
		}
	}
	if n := w.ACPReadCount(acpPrompt); n != 2 {
		t.Fatalf("the agent was prompted %d times, want once by the person and once by attn", n)
	}
}

// restartedAgents are the stand-ins of each chat harness but Agy's, which plays a recording and so cannot be told to
// end a run with no reply. Agy's chats run on the ACP engine the other three have in common.
func restartedAgents() []rungAgent {
	agents := rungAgents()
	for _, h := range []fakeagent.Harness{fakeagent.OpenCode, fakeagent.Pi} {
		acp := agents[1]
		acp.harness = h
		agents = append(agents, acp)
	}
	return agents
}

func TestAfterARestartAChatKeepsWhatAttnHandedItAndItsSilentRunAndItsAgentReadsOnlyTheNextWords(t *testing.T) {
	for _, agent := range restartedAgents() {
		t.Run(string(agent.harness), func(t *testing.T) {
			w := newWorld(t, agent.harness)
			if agent.harness == fakeagent.Pi {
				w.SignInToACP(fakeagent.PiACPAgentName)
			}
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session := chatAtRest(t, w, app, agent.harness)
			ring := func(app *testworld.Peer, news, answer string) {
				t.Helper()
				answered := agent.expects(t, w, app, session, answer)
				mark := len(app.Log())
				sendAgentMessage(t, w.Client(), "lead", session, news)
				answered()
				turnEnded(app, session, mark)
				readInbox(t, w.Client(), session, 0)
			}
			ring(app, "the build is red", "On it.")
			ring(app, "the build is green", noReply)
			shown := func(app *testworld.Peer, id string) []string {
				screen := watchChat(t, app, session, id, nil)
				screen.awaitState(statusIs(protocol.ChatStatusIdle))
				return cardTexts(screen.rows)
			}
			before := shown(app, "screen-1")

			w.restart()
			app = w.App()
			testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			if after := shown(app, "screen-2"); !slices.Equal(after, before) || len(after) == 0 {
				t.Fatalf("after a restart the chat shows %q, want %q", after, before)
			}
			if r := talkToChat(app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: protocol.SessionID(session)}); r.Success {
				t.Fatal("a chat whose last run ended with no reply was continued")
			}
			peek, err := w.Client().AgentPeek(session)
			if err != nil {
				t.Fatalf("peek: %v", err)
			}
			if reply := protocol.Deref(peek.LastAssistantMessage); strings.Contains(reply, noReply) || reply == "" {
				t.Fatalf("after a silent run the chat's last reply reads %q, want the reply before it", reply)
			}

			sendToChat(t, app, session, "words-after", "say \"back\"")
			var read string
			if agent.harness == fakeagent.Claude {
				task := w.HeadlessTask()
				read = task.Prompt
				task.Answer("back")
			} else {
				read = w.AwaitACPRead(acpPrompt).Text
			}
			if read != "say \"back\"" {
				t.Fatalf("after the restart the agent read %q, want the person's words alone", read)
			}
		})
	}
}

func TestContinueRunsAgainARunAttnStarted(t *testing.T) {
	for _, fake := range append(chatFakes(), acpChatFake(fakeagent.OpenCode), acpChatFake(fakeagent.Pi)) {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			if fake.harness == fakeagent.Pi {
				w.SignInToACP(fakeagent.PiACPAgentName)
			}
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session := fake.idle(t, w, app)
			sent := protocol.SessionID(session)
			if fake.harness != fakeagent.Claude {
				held, _ := fake.held(t)
				turnEnded(app, session, sendToChat(t, app, session, "words-1", "noted "+held))
				fake.prompted(t, w, session)
			}
			sendAgentMessage(t, cli, "lead", session, "the build is red")
			fake.prompted(t, w, session)
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			stopping := len(app.Log())
			requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent}))
			fake.stopped(t, w, session)
			testworld.AwaitSessionSince(app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

			w.restart()
			app = w.App()
			testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			screen := watchChat(t, app, session, "screen-1", nil)
			requireTalked(t, "continue", talkToChat(app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: sent}))
			if got := fake.prompted(t, w, session); !strings.Contains(got, "Carry on from where you stopped.") {
				t.Fatalf("Continue gave the agent %q, want it told to carry on", got)
			}
			if state := screen.awaitState(statusIs(protocol.ChatStatusWorking)); protocol.Deref(state.Silent) {
				t.Fatal("the run the person continued reports that it has nothing to show")
			}
			read, err := w.Client().SessionTranscript(session, "")
			if err != nil {
				t.Fatalf("read the chat's transcript: %v", err)
			}
			if kept := transcriptTexts(read.Events); slices.ContainsFunc(kept, func(e string) bool { return strings.HasPrefix(e, "user: ") && strings.Contains(e, "Carry on") }) {
				t.Fatalf("the transcript holds the text that continued the run as the person's: %q", kept)
			}
		})
	}
}

func TestARunThePersonContinuesShowsFromItsStartAndMayEndWithNoReplyOnlyWhenAttnStartedTheFirst(t *testing.T) {
	for _, tc := range []struct {
		name      string
		byAttn    bool
		continues int
	}{{"attn started it", true, 1}, {"attn started it and it was continued twice", true, 2}, {"the person started it", false, 1}} {
		t.Run(tc.name, func(t *testing.T) {
			w := newWorld(t, fakeagent.Claude)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session := chatAtRest(t, w, app, fakeagent.Claude)
			sent := protocol.SessionID(session)
			screen := watchChat(t, app, session, "screen-1", nil)
			if tc.byAttn {
				sendAgentMessage(t, cli, "lead", session, "the build is red")
			} else {
				sendToChat(t, app, session, "words-1", "is the build red?")
			}
			running, mark := w.HeadlessTask(), 0
			for i := range tc.continues {
				screen.awaitState(statusIs(protocol.ChatStatusWorking))
				stop, again := "stop-"+strconv.Itoa(i), "continue-"+strconv.Itoa(i)
				requireTalked(t, "stop", talkToChat(app, stop, protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: stop, SessionID: sent}))
				screen.awaitState(statusIs(protocol.ChatStatusIdle))
				mark = len(app.Log())
				requireTalked(t, "continue", talkToChat(app, again, protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: again, SessionID: sent}))
				running = w.HeadlessTask()
			}
			if state := screen.awaitState(statusIs(protocol.ChatStatusWorking)); protocol.Deref(state.Silent) || state.StopTarget == nil {
				t.Fatalf("while the continued run works the chat's state is %+v, want it to show that it works", state)
			}
			lines := attnRows(screen.rows)
			if len(lines) == 0 || !strings.Contains(lines[len(lines)-1].Text, "Carry on") {
				t.Fatalf("while the continued run works the chat shows %q, want the line of what continued it", cardTexts(screen.rows))
			}
			running.Answer(noReply)
			turnEnded(app, session, mark)
			screen.awaitState(statusIs(protocol.ChatStatusIdle))
			said := slices.ContainsFunc(screen.rows, func(r chatRow) bool { return r.Tag == "assistant" && r.Text == noReply })
			if left := len(attnRows(screen.rows)); said == tc.byAttn || (left < len(lines)) != tc.byAttn {
				t.Fatalf("after the continued run said %s the chat shows %q", noReply, cardTexts(screen.rows))
			}
		})
	}
}

func TestContinueRunsAgainTheFailedRunThatASilentRunFollowed(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session := chatAtRest(t, w, app, fakeagent.Claude)
	screen := watchChat(t, app, session, "screen-1", nil)
	sendToChat(t, app, session, "words-1", "fix the build")
	w.HeadlessTask().Fail("the agent stopped")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	failed := cardTexts(screen.rows)
	mark := len(app.Log())
	sendAgentMessage(t, cli, "lead", session, "the build is red")
	w.HeadlessTask().Answer(noReply)
	turnEnded(app, session, mark)
	if after := cardTexts(watchChat(t, app, session, "screen-2", nil).opened()); !slices.Equal(after, failed) {
		t.Fatalf("after the silent run the chat shows %q, want the failed run alone, %q", after, failed)
	}
	requireTalked(t, "continue", talkToChat(app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: protocol.SessionID(session)}))
	if got := w.HeadlessTask().Prompt; !strings.Contains(got, "Carry on from where you stopped.") {
		t.Fatalf("Continue gave the agent %q, want it told to carry on", got)
	}
}

func TestAnAnswerThatASilentRunFollowsAtOnceStillMarksTheBotsChatAndRingsThePhone(t *testing.T) {
	w, app, cli, phone := phonePushWorldRunning(t, false, false, pairHybrid, fakeagent.Codex)
	registerSessions(t, w, cli, "lead")
	turnBotsOn(t, app)
	setSetting(t, app, "new_chat_harness", string(fakeagent.Codex))
	made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	session := string(made.SessionID)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	fake := acpChatFake(fakeagent.Codex)
	turnEnded(app, session, sendToChat(t, app, session, "words-1", "noted say "+strconv.Quote(noReply)))
	fake.prompted(t, w, session)
	phone.expect("waiting", "noted")
	settleFromApp(app, testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) }))

	held, release := fake.held(t)
	mark := sendToChat(t, app, session, "words-2", strings.Replace(held, "gate", "deaf", 1))
	fake.prompted(t, w, session)
	screen := watchChat(t, app, session, "screen-1", nil)
	sendPeerMessage(t, cli, "lead", session, "the build is red", "steer")
	screen.awaitState(func(s protocol.ChatState) bool { return len(s.Inbox) == 1 })
	release()
	fake.prompted(t, w, session)
	turnEnded(app, session, mark)
	phone.expectLoud("waiting", "after the gate")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
}

func TestAfterARestartAnAnswerThatASilentRunFollowsAtOnceStillOpensATurn(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	turnBotsOn(t, app)
	setSetting(t, app, "new_chat_harness", string(fakeagent.Codex))
	made := runBot[protocol.Bot](t, w.Client(), "bot new", command.BotNewArgs{Name: "Ledger"})
	session := string(made.SessionID)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	fake := acpChatFake(fakeagent.Codex)
	turnEnded(app, session, sendToChat(t, app, session, "words-1", "noted say "+strconv.Quote(noReply)))
	fake.prompted(t, w, session)
	settleFromApp(app, testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) }))

	w.restart()
	app = w.App()
	testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && !protocol.Deref(s.TurnOwed)
	})
	registerSessions(t, w, w.Client(), "lead")
	held, release := fake.held(t)
	mark := sendToChat(t, app, session, "words-2", strings.Replace(held, "gate", "deaf", 1))
	fake.prompted(t, w, session)
	screen := watchChat(t, app, session, "screen-1", nil)
	sendPeerMessage(t, w.Client(), "lead", session, "the build is red", "steer")
	screen.awaitState(func(s protocol.ChatState) bool { return len(s.Inbox) == 1 })
	release()
	fake.prompted(t, w, session)
	if rested := turnEnded(app, session, mark); !protocol.Deref(rested.TurnOwed) {
		t.Fatal("the bot answered the person and then ended a run with no reply, and the chat owes no turn")
	}
}

func TestAScreenOpenedInAPersonsRunKeepsShowingItWhenAttnSteersTheRun(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session := chatAtRest(t, w, app, fakeagent.Codex)
	fake := acpChatFake(fakeagent.Codex)
	held, release := fake.held(t)
	mark := sendToChat(t, app, session, "words-1", held)
	fake.prompted(t, w, session)
	inCall := func(r chatRow) bool { return r.Tag == "call" }
	watchChat(t, app, session, "screen-1", nil).awaitRow(inCall)
	screen := watchChat(t, app, session, "screen-2", nil)
	screen.awaitRow(inCall)
	before := cardTexts(screen.rows)
	sendPeerMessage(t, cli, "lead", session, "the build is red", "steer")
	state := screen.awaitState(func(s protocol.ChatState) bool {
		return protocol.Deref(s.Silent) || len(attnRows(screen.rows)) > 0
	})
	if after := cardTexts(screen.rows); protocol.Deref(state.Silent) || len(after) != len(before)+1 || !slices.Equal(after[:len(before)], before) {
		t.Fatalf("after attn steered the person's run the screen shows %q, want attn's line after %q", after, before)
	}
	release()
	turnEnded(app, session, mark)
}

func TestStoppingAPiChatDoesNotHandItsAgentAgainWhatAttnHandedItInOnePrompt(t *testing.T) {
	w := newWorld(t, fakeagent.Pi)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead", "reviewer")
	fake := acpChatFake(fakeagent.Pi)
	session := fake.idle(t, w, app)
	holds, _ := fake.held(t)
	turnEnded(app, session, sendToChat(t, app, session, "words-1", "noted "+holds))
	fake.prompted(t, w, session)
	held, release := fake.held(t)
	sendToChat(t, app, session, "words-2", strings.Replace(held, "gate", "deaf", 1))
	fake.prompted(t, w, session)
	screen := watchChat(t, app, session, "screen-1", nil)
	for i, from := range []string{"lead", "reviewer"} {
		sendPeerMessage(t, cli, from, session, "news of "+from, "steer")
		screen.awaitState(func(s protocol.ChatState) bool { return len(s.Inbox) == i+1 })
	}
	release()
	if prompt := fake.prompted(t, w, session); !strings.Contains(prompt, "news of lead") || !strings.Contains(prompt, "news of reviewer") {
		t.Fatalf("after its run the agent was given %q, want both messages in one prompt", prompt)
	}
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "attn" })
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: protocol.SessionID(session)}))
	fake.stopped(t, w, session)
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	const words = "say \"back\""
	sendToChat(t, app, session, "words-3", words)
	if got := fake.prompted(t, w, session); got != words {
		t.Fatalf("after the stop the agent read %q, want the person's words alone", got)
	}
}

func TestAHarnessAChatSwitchesToIsToldWhatAttnHandedItAndWhichRunEndedWithNoReply(t *testing.T) {
	for _, tc := range []struct {
		from, to int
		model    string
	}{{0, 1, "gpt-5.5"}, {1, 0, "claude-sonnet-fake"}, {1, 2, "opencode/big-pickle"}, {2, 3, ""}, {3, 1, "gpt-5.5"}} {
		agents := restartedAgents()
		agent, next := agents[tc.from], agents[tc.to]
		t.Run(string(agent.harness)+" to "+string(next.harness), func(t *testing.T) {
			w := newWorld(t, agent.harness, next.harness)
			if agent.harness == fakeagent.Pi || next.harness == fakeagent.Pi {
				w.SignInToACP(fakeagent.PiACPAgentName)
			}
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session := chatAtRest(t, w, app, agent.harness)
			answered := agent.expects(t, w, app, session, noReply)
			mark := len(app.Log())
			sendAgentMessage(t, cli, "lead", session, "the build is red")
			answered()
			turnEnded(app, session, mark)

			switchTo(t, app, session, "model-1", next.harness, tc.model)
			sendToChat(t, app, session, "words-1", "and now?")
			var told string
			if next.harness == fakeagent.Claude {
				task := w.HeadlessTask()
				told = task.Prompt
				task.Answer("noted")
			} else {
				told = w.AwaitACPRead(acpPrompt).Text
			}
			requireTold(t, string(next.harness), told, []string{"<attn from=\"lead\">\n", "<assistant replied=\"nothing\"/>"}, []string{noReply + "\n</assistant>"}, "and now?")
		})
	}
}

func TestAnIdleClaudeChatCompactsAfterARunAttnStartedWithAndWithoutAReply(t *testing.T) {
	for name, answer := range map[string]string{"a reply": "On it.", "no reply": noReply} {
		t.Run(name, func(t *testing.T) {
			w := newWorld(t, fakeagent.Claude)
			app, cli := w.App(), w.Client()
			for key, value := range map[string]string{"chat_idle_compaction_enabled": "true", "chat_idle_compaction": "before_cache_expires"} {
				setSetting(t, app, key, value)
			}
			registerSessions(t, w, cli, "lead")
			session := chatAtRest(t, w, app, fakeagent.Claude)
			mark := len(app.Log())
			sendAgentMessage(t, cli, "lead", session, "the build is red")
			w.HeadlessTask().AnswerWithCache(answer, 300_000, 5*time.Minute)
			turnEnded(app, session, mark)
			w.awaitArmed(harness.ChatCompactTimer)
			w.advance(3 * time.Minute)
			compact := w.HeadlessTask()
			if compact.Prompt != "/compact" {
				t.Fatalf("after a run attn started the idle chat sent %q, want /compact", compact.Prompt)
			}
			compact.StartCompacting()
			w.HeadlessTask().Compacted(300_000, 20_000)
			w.HeadlessTask().Answer("")
			screen := watchChat(t, app, session, "screen-1", nil)
			screen.awaitRow(func(r chatRow) bool {
				return r.Tag == "notice" && r.Text == "Compacted while idle · 300k → 20k tokens"
			})
		})
	}
}

func TestAChatOpensOnItsNewestEntriesThatShowPastADozenSilentRuns(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	senders := []string{"lead", "reviewer"}
	registerSessions(t, w, cli, senders...)
	session := chatAtRest(t, w, app, fakeagent.Codex)
	turnEnded(app, session, sendToChat(t, app, session, "words-1", "call 30"))
	turnEnded(app, session, sendToChat(t, app, session, "words-2", "noted say \"NO_REPLY\""))
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	before := cardTexts(screen.rows)
	for i := range 12 {
		mark := len(app.Log())
		sendAgentMessage(t, cli, senders[i%2], session, "build "+strconv.Itoa(i)+" is green")
		turnEnded(app, session, mark)
		readInbox(t, cli, session, 0)
	}
	if got := cardTexts(watchChat(t, app, session, "screen-2", nil).opened()); !slices.Equal(got, before) {
		t.Fatalf("after a dozen silent runs the chat opens on %q, want %q", got, before)
	}
	if got := cardTexts(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows); !slices.Equal(got, before) {
		t.Fatalf("after a dozen silent runs a page of the chat holds %q, want %q", got, before)
	}
}
