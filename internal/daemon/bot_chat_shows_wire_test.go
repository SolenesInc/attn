package daemon_test

import (
	"database/sql"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const botChatShows = "bot_chat_shows"

// endedRuns is the value of bot_chat_shows on each ended run of a chat, oldest first, as a later attn reads it.
func endedRuns(t *testing.T, w *world, session protocol.SessionID) []string {
	t.Helper()
	log, err := chatlog.Open(filepath.Join(w.Dir, chatlog.FileName))
	if err != nil {
		t.Fatal(err)
	}
	defer log.Close()
	page, err := log.Chat(string(session)).Page(t.Context(), 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	ended := []string{}
	for _, e := range page.Entries {
		if end, ok := e.Data.(chatlog.End); ok {
			ended = append(ended, end.Shows)
		}
	}
	return ended
}

func requireEnded(t *testing.T, w *world, session protocol.SessionID, when string, want ...string) {
	t.Helper()
	if got := endedRuns(t, w, session); !slices.Equal(got, want) {
		t.Fatalf("%s the chat's ended runs carry %q, want %q", when, got, want)
	}
}

// chatShows is the shows of the chat's state for a screen that opens it now, empty when the state has none.
func chatShows(t *testing.T, app *testworld.Peer, session protocol.SessionID, screen string) string {
	t.Helper()
	opened := watchChat(t, app, string(session), screen, nil)
	opened.next()
	return string(protocol.Deref(opened.state().Shows))
}

func requireShows(t *testing.T, app *testworld.Peer, session protocol.SessionID, screen, when, want string) {
	t.Helper()
	if got := chatShows(t, app, session, screen); got != want {
		t.Fatalf("%s the chat's state shows %q, want %q", when, got, want)
	}
}

func TestABotsRunsKeepTheBotChatShowsThatTheirAgentStartedWith(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			b := newChangedBot(t, fake)
			session := b.bot.SessionID
			requireShows(t, b.app, session, "before", "before its first run", "sent")
			b.reads("hello")
			ended := []string{"sent"}
			requireEnded(t, b.world, session, "after the first run", ended...)
			screen := watchChat(t, b.app, string(session), "watching", nil)
			screen.next()
			for _, value := range []string{"last", "sent", "all", "sent", "last", "all", "last"} {
				setSetting(t, b.app, botChatShows, value)
				screen.awaitState(func(s protocol.ChatState) bool { return protocol.Deref(s.Shows) == protocol.ChatShows(value) })
				b.reads("under " + value)
				ended = append(ended, value)
				requireEnded(t, b.world, session, "after a change to "+value, ended...)
				requireShows(t, b.app, session, "after-"+value+"-"+strings.Join(ended, "-"), "after a run under "+value, value)
			}

			held, release := fake.held(t)
			mark := sendToChat(t, b.app, string(session), "held", held)
			fake.prompted(t, b.world, string(session))
			setSetting(t, b.app, botChatShows, "sent")
			release()
			turnEnded(b.app, string(session), mark)
			requireEnded(t, b.world, session, "after a change while the run was open", append(ended, "last")...)
			b.reads("and now?")
			requireEnded(t, b.world, session, "after the run that followed", append(ended, "last", "sent")...)
		})
	}
}

func TestABotsAgentReadsAndReachesTheBotChatShowsItsRunsCarry(t *testing.T) {
	b := newChangedBot(t, claudeChatFake())
	session := string(b.bot.SessionID)
	for _, row := range []struct{ value, tells string }{
		{"all", "- Skip status chatter"},
		{"last", "- Your newest text shows while you work"},
		{"sent", "- The user sees only what you send with `say`"},
	} {
		setSetting(t, b.app, botChatShows, row.value)
		mark := sendToChat(t, b.app, session, "words-"+row.value, "hello")
		task := b.HeadlessTask()
		if !strings.Contains(task.Instructions, row.tells) {
			t.Errorf("under %s the bot's agent does not read %q", row.value, row.tells)
		}
		if raw := string(task.MCPServers); !strings.Contains(raw, "shows="+row.value+`"`) {
			t.Errorf("under %s the bot's agent reaches attn's tools with %s", row.value, raw)
		}
		task.Answer("ok")
		turnEnded(b.app, session, mark)
	}
	if refused := trySetSetting(b.app, botChatShows, "some"); protocol.Deref(refused.Success) {
		t.Fatal("bot_chat_shows took the value some")
	}
}

func TestACodexBotWhoseSettingChangesWhileItsAgentOpensItsSessionRunsWithWhatAnAgentStartedWith(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	release := w.HoldACPSessionNew()
	app, _, bot := idleBot(t, w, fakeagent.Codex)
	session := bot.SessionID
	mark := sendToChat(t, app, string(session), "words-1", "hello")
	w.AwaitACPRead("session/new")
	setSetting(t, app, botChatShows, "last")
	release()
	turnEnded(app, string(session), mark)
	resumed := w.AwaitACPRead("session/resume")
	for _, server := range resumed.Servers {
		if server.Name == "attn" && !strings.HasSuffix(server.URL, "shows=last") {
			t.Errorf("the agent that ran the words reaches attn's tools at %s, want shows=last", server.URL)
		}
	}
	requireEnded(t, w, session, "after the run", "last")
}

func TestABotOnAnACPAgentThatCannotTakeItsSessionUpKeepsItsBotChatShowsUntilItNextStarts(t *testing.T) {
	w, fake := newWorld(t, fakeagent.Codex), acpChatFake(fakeagent.Codex)
	w.OfferNoACPResume()
	turnChatsOn(t, w.App(), fake.harness)
	b := &changedBot{world: w, t: t, fake: fake}
	b.app, b.cli, b.bot = idleBot(t, w, fake.harness)
	session := b.bot.SessionID
	b.reads("hello")
	setSetting(t, b.app, botChatShows, "last")
	b.reads("and now?")
	requireEnded(t, b.world, session, "after a change its agent could not restart for", "sent", "sent")
	requireShows(t, b.app, session, "kept", "while its agent runs on", "sent")

	reloadChat(t, b.app, string(session))
	b.reads("after a reload")
	requireEnded(t, b.world, session, "once its agent started again", "sent", "sent", "last")
}

func TestARoutineRunAndANormalChatCarryNoBotChatShowsAndKeepTheirAgentThroughAChange(t *testing.T) {
	r := newRoutineWorld(t)
	r.hourly("Mail", "Read the mail.")
	r.run("Mail")
	first := r.HeadlessTask()
	routine := r.chatOf(1)
	if raw := string(first.MCPServers); strings.Contains(raw, "shows=") || !strings.Contains(raw, "/mcp") {
		t.Errorf("a routine's agent reaches attn's tools with %s, want no shows", raw)
	}
	plain := acpChat(t, r.world, r.app, fakeagent.Claude, "")
	testworld.AwaitSession(r.app, plain, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	mark := sendToChat(t, r.app, plain, "plain-1", "hello")
	hello := r.HeadlessTask()
	hello.Answer("hi")
	turnEnded(r.app, plain, mark)
	first.Answer("nothing new")
	turnEnded(r.app, string(routine), 0)

	setSetting(t, r.app, botChatShows, "last")
	mark = sendToChat(t, r.app, plain, "plain-2", "and now?")
	again := r.HeadlessTask()
	again.Answer("hi again")
	turnEnded(r.app, plain, mark)
	if !slices.Equal(again.Argv, hello.Argv) {
		t.Error("a change of bot_chat_shows restarted the agent of a normal chat")
	}
	mark = len(r.app.Log())
	r.say(routine, "and the rest?")
	more := r.HeadlessTask()
	more.Answer("none")
	turnEnded(r.app, string(routine), mark)
	if !slices.Equal(more.Argv, first.Argv) {
		t.Error("a change of bot_chat_shows restarted the agent of a routine's chat")
	}
	requireEnded(t, r.world, routine, "in a routine's chat", "", "")
	requireEnded(t, r.world, protocol.SessionID(plain), "in a normal chat", "", "")
	requireShows(t, r.app, routine, "routine", "in a routine's chat", "")
	requireShows(t, r.app, protocol.SessionID(plain), "plain", "in a normal chat", "")
}

func TestABotsChatStateNamesItsBotChatShowsThroughASwitchAModelAndALogOfAnOlderAttn(t *testing.T) {
	b := newChangedBot(t, acpChatFake(fakeagent.Codex), fakeagent.Claude)
	session := b.bot.SessionID
	screen := watchChat(t, b.app, string(session), "unstarted", nil)
	screen.next()
	screen.awaitState(func(s protocol.ChatState) bool { return s.Model != nil && protocol.Deref(s.Model.Model) != "" })
	setSetting(t, b.app, botChatShows, "last")
	screen.awaitState(func(s protocol.ChatState) bool { return protocol.Deref(s.Shows) == "last" })
	requireTalked(t, "pick luna", pickModel(t, b.app, string(session), "model-1", "gpt-6-luna", "high"))
	requireShows(t, b.app, session, "model", "after a change of its model", "last")
	b.reads("hello")
	switchTo(t, b.app, string(session), "switch-1", fakeagent.Claude, "claude-sonnet-fake")
	requireShows(t, b.app, session, "switched", "after a switch of its harness", "last")

	b.stop()
	func() {
		db, err := sql.Open("sqlite3", filepath.Join(b.Dir, chatlog.FileName))
		if err != nil {
			t.Fatal(err)
		}
		defer db.Close()
		for _, column := range []string{"desired", "applied"} {
			if _, err := db.Exec("UPDATE chat SET " + column + " = json_remove(" + column + ", '$.shows') WHERE " + column + " <> ''"); err != nil {
				t.Fatal(err)
			}
		}
	}()
	b.start()
	b.app = b.App()
	testworld.AwaitSessionFromConnect(b.app, string(session), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	requireShows(t, b.app, session, "old-idle", "in an older attn's log with no agent", "last")
}
