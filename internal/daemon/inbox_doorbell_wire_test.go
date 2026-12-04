package daemon_test

import (
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

func sessionTendingASeed(t *testing.T, w *world) (*bubbleClaude, string) {
	t.Helper()
	cli := w.Client()
	day := w.bubbleClaude(t, w.App(), "shop")
	registerSessions(t, w, cli, "sender")
	seed := plantSeedAs(t, cli, day.id, "Ship the cache fix")
	lifeMove(t, cli, day.id, seed, "tend", "", "")
	return day, seed
}

func TestOneSessionsMailboxesShareOneDoorbellAndItsThreeAttempts(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		day, seed := sessionTendingASeed(t, w)
		if err := day.cli.UpdateState(protocol.TerminalID(day.self), protocol.StateWorking); err != nil {
			t.Fatal(err)
		}
		sendAgentMessage(t, cli, "sender", day.id, "To the session")
		sendAgentMessage(t, cli, "sender", seed, "To the seed it tends")
		day.reply("Later. <!-- attn:state=idle -->")
		if got := day.promptsContaining(inboxDoorbell); got != 1 {
			t.Fatalf("mail to two mailboxes of one session rang %d doorbells, want one: %q", got, day.prompts())
		}
		for attempt := 2; attempt <= 3; attempt++ {
			w.advance(5 * time.Minute)
			day.reply("Later. <!-- attn:state=idle -->")
			if got := day.promptsContaining(inboxDoorbell); got != attempt {
				t.Fatalf("doorbells=%d after %d attempt delays, want %d", got, attempt-1, attempt)
			}
		}
		w.advance(2 * time.Hour)
		if got := day.promptsContaining(inboxDoorbell); got != 3 {
			t.Fatalf("one session's two mailboxes rang %d doorbells, want inbox.MaxAttempts=3 in total", got)
		}
	})
}

func TestAPlainMessageToAnotherMailboxWaitsForTheNextDoorbell(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		day, seed := sessionTendingASeed(t, w)
		sendAgentMessage(t, cli, "sender", day.id, "To the session")
		day.reply("Later. <!-- attn:state=idle -->")
		w.advance(time.Millisecond)
		sendAgentMessage(t, cli, "sender", seed, "To the seed it tends")
		synctest.Wait()
		if got := day.promptsContaining(inboxDoorbell); got != 1 {
			t.Fatalf("a plain message to another mailbox rang an outstanding doorbell again: %q", day.prompts())
		}
		w.advance(5 * time.Minute)
		day.reply("Later. <!-- attn:state=idle -->")
		if got := day.promptsContaining(inboxDoorbell); got != 2 {
			t.Fatalf("doorbells=%d after the attempt delay, want the next ring", got)
		}
	})
}

func TestAnAnswerToAnotherMailboxIsTypedWhileTheDoorbellIsOutstanding(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		day, seed := sessionTendingASeed(t, w)
		asked, err := cli.AskOpen(protocol.SessionID(day.id), seed, cacheAsk, "", w.Path("shop"))
		if err != nil {
			t.Fatal(err)
		}
		sendAgentMessage(t, cli, "sender", day.id, "To the session")
		day.reply("Later. <!-- attn:state=idle -->")
		if got := day.promptsContaining(inboxDoorbell); got != 1 {
			t.Fatalf("doorbells=%d, want one", got)
		}
		w.advance(time.Millisecond)
		answerAsk(t, w.App(), asked.ID)
		synctest.Wait()
		if got := day.promptsContaining(startedAnswer); got != 1 {
			t.Fatalf("the answer about %s waited for the outstanding doorbell: %q", seed, day.prompts())
		}
	})
}

func TestAReadOfOneMailboxLetsMailToAnotherRingAtOnce(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		day, seed := sessionTendingASeed(t, w)
		sendAgentMessage(t, cli, "sender", day.id, "To the session")
		day.reply("Later. <!-- attn:state=idle -->")
		if got := inboxContents(readInbox(t, cli, day.id, 0).Items); got != "To the session" {
			t.Fatalf("inbox=%q", got)
		}
		w.advance(time.Millisecond)
		sendAgentMessage(t, cli, "sender", seed, "To the seed after the read")
		day.reply("Read. <!-- attn:state=idle -->")
		if got := day.promptsContaining(inboxDoorbell); got != 2 {
			t.Fatalf("mail after the read rang %d doorbells in total, want the second at once: %q", got, day.prompts())
		}
	})
}

func TestACrewMembersNextDayIsRungAtOnce(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		writeCrewCharter(t, w, "trellis")
		w.restart()
		app, cli := w.App(), w.Client()
		setSetting(t, app, "crew.mail_start_limit", "0")
		registerSessions(t, w, cli, "sender")
		first := w.bootBubbleClaude(t, string(startCrew(t, cli, "trellis", "").SessionID))
		sendAgentMessage(t, cli, "sender", first.id, "For whichever day reads it")
		first.reply("Later. <!-- attn:state=idle -->")
		if got := first.promptsContaining(inboxDoorbell); got != 1 {
			t.Fatalf("first day doorbells=%d, want one", got)
		}
		crewHandoff(t, cli, first.id, "sleep unread", false)
		next := w.bootBubbleClaude(t, string(startCrew(t, cli, "trellis", "").SessionID))
		next.reply("Ready. <!-- attn:state=idle -->")
		if got := next.promptsContaining(inboxDoorbell); got != 1 {
			t.Fatalf("the next day waited for the first day's doorbell: %q", next.prompts())
		}
	})
}

func TestAMemberWhoReadItsMailIsStartedAtOnceForTheNextMessage(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		writeCrewCharter(t, w, "trellis")
		w.restart()
		app, cli := w.App(), w.Client()
		giveImportedMemberAHarness(t, cli, "trellis")
		setSetting(t, app, "crew.heartbeat_enabled", "false")
		setSetting(t, app, "crew.away_close_enabled", "false")
		registerSessions(t, w, cli, "sender")
		sent := sendAgentMessage(t, cli, "sender", "trellis", "read on the first day")
		day := w.bootBubbleClaude(t, string(sent.TargetSessionID))
		day.reply("Ready. <!-- attn:state=idle -->")
		readInbox(t, cli, day.id, 0)
		crewHandoff(t, cli, day.id, "sleep after reading", false)
		next := sendAgentMessage(t, cli, "sender", "trellis", "for the next day")
		synctest.Wait()
		if next.TargetSessionID == "" || string(next.TargetSessionID) == day.id {
			t.Fatalf("the read left the first day's wake waiting: %+v", next)
		}
	})
}

func TestAReopenedSessionWaitsOutTheDoorbellItHadBeforeItsClose(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		day := w.bubbleClaude(t, app, "shop")
		registerSessions(t, w, cli, "sender")
		sendAgentMessage(t, cli, "sender", day.id, "Before the close")
		day.reply("Later. <!-- attn:state=idle -->")
		if got := day.promptsContaining(inboxDoorbell); got != 1 {
			t.Fatalf("doorbells before the close=%d, want one", got)
		}
		closePane(app, sessionPane{session: day.id})
		if reopened := reopenOverTheWebSocket(app, day.id); !reopened.Success {
			t.Fatalf("reopen %s: %s", day.id, protocol.Deref(reopened.Error))
		}
		back := w.bootBubbleClaude(t, day.id)
		back.reply("Ready. <!-- attn:state=idle -->")
		if got := back.promptsContaining(inboxDoorbell); got != 0 {
			t.Fatalf("the reopened session was rung again inside the attempt delay: %q", back.prompts())
		}
		w.advance(5 * time.Minute)
		back.reply("Later. <!-- attn:state=idle -->")
		if got := back.promptsContaining(inboxDoorbell); got != 1 {
			t.Fatalf("doorbells after the attempt delay=%d, want one: %q", got, back.prompts())
		}
	})
}

func TestALapsedSteerUnderAnActiveDoorbellReArmsTheDoorbellTimer(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		day, _ := sessionTendingASeed(t, w)
		sendAgentMessage(t, cli, "sender", day.id, "First unread message")
		day.reply("Later. <!-- attn:state=idle -->")
		if got := day.promptsContaining(inboxDoorbell); got != 1 {
			t.Fatalf("doorbells=%d, want one", got)
		}

		w.advance(time.Minute)
		steered := sendPeerMessage(t, cli, "sender", day.id, "Lapsed steer while idle", "steer")
		if steered.Status != protocol.AgentMsgStatusQueued || strings.Contains(steered.Detail, "attempt id") {
			t.Fatalf("lapsed steer under an active doorbell = %+v, want queued without a lane error", steered)
		}
		if got := day.promptsContaining(inboxDoorbell); got != 1 {
			t.Fatalf("lapsed steer rang an extra doorbell immediately: %q", day.prompts())
		}

		w.advance(4 * time.Minute)
		day.reply("Reading now. <!-- attn:state=idle -->")
		if got := day.promptsContaining(inboxDoorbell); got != 2 {
			t.Fatalf("doorbells=%d after the remaining attempt delay, want the re-armed timer to ring: %q", got, day.prompts())
		}
	})
}

func TestAnUnreadablePendingSeedDoesNotBreakInboxResolutionForOtherSessions(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		w.stop()
		db, err := store.NewWithDB(config.DBPath())
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.PutInbox(inbox.Item{
			ID:   "orphaned-seed-item",
			To:   who.ToTenderOf("s-missing1"),
			Kind: inbox.Notice,
			Text: "orphaned seed notice",
		}, time.Now()); err != nil {
			t.Fatal(err)
		}
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}
		w.start()
		app, cli := w.App(), w.Client()
		day := w.bubbleClaude(t, app, "shop")
		registerSessions(t, w, cli, "sender")

		sendAgentMessage(t, cli, "sender", day.id, "Still reaches healthy sessions")
		items := readInbox(t, cli, day.id, 0).Items
		if len(items) != 1 || items[0].Content != "Still reaches healthy sessions" {
			t.Fatalf("healthy session inbox = %+v, want its message despite an unreadable pending seed", items)
		}
	})
}
