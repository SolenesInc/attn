package daemon_test

import (
	"slices"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

// awaitUnread waits until the bot has that many unread messages and that last line, and answers with the time of the line.
func (r *routineWorld) awaitUnread(step string, unread int, line string) string {
	r.t.Helper()
	r.t.Logf("%s: the bot has %d unread and says %q", step, unread, line)
	at := ""
	shown := func(bots []protocol.Bot) bool {
		return slices.ContainsFunc(bots, func(b protocol.Bot) bool {
			at = protocol.Deref(b.LastLineAt)
			return b.ID == r.bot.ID && protocol.Deref(b.LastLine) == line && protocol.Deref(b.Unread) == unread && (b.Unread == nil) == (unread == 0)
		})
	}
	app := r.App()
	if !shown(app.Initial.Bots) {
		testworld.Await(app, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool { return shown(m.Bots) })
	}
	return at
}

func TestABotCountsWhatCameSinceTheUserSettledItsTurnAndKeepsTheTimeOfItsLastLine(t *testing.T) {
	r, _ := askingBot(t)
	if at := r.awaitUnread("before it said anything", 0, ""); at != "" {
		t.Errorf("a bot without a last line has the time %q", at)
	}
	const reply = "Two renew this month."
	r.talk("hello", reply)
	replied := r.awaitUnread("after a reply", 1, reply)
	if _, err := time.Parse(time.RFC3339, replied); err != nil {
		t.Errorf("the reply's time: %v", err)
	}

	r.advance(time.Minute)
	rent := r.hourly("Rent check", "Check the rent.")
	chat, asked := r.routineAsks(rent)
	if at := r.awaitUnread("after a question", 2, askedFirst); at <= replied {
		t.Errorf("the question came at %q, want a time after the reply's, %q", at, replied)
	}
	if err := r.cli.AskClose(chat, asked.ID, "No longer needed."); err != nil {
		t.Fatal(err)
	}
	if at := r.awaitUnread("after the question was withdrawn", 1, reply); at != replied {
		t.Errorf("the reply's time became %q, want %q again", at, replied)
	}

	chat, asked = r.routineAsks(rent)
	r.awaitUnread("after another question", 2, askedFirst)
	r.run("Rent check")
	r.reports(rent.ID, "The rent is due.")
	r.HeadlessTask().Answer("Your rent is due.")
	r.awaitUnread("after the bot wrote by itself", 3, "Your rent is due.")
	if err := r.cli.AskClose(chat, asked.ID, "No longer needed."); err != nil {
		t.Fatal(err)
	}
	r.awaitUnread("after the question before that message was withdrawn", 2, "Your rent is due.")

	r.run("Rent check")
	r.HeadlessTask().Fail("the network is down")
	failed := r.awaitOutcome(rent.ID, "failed")
	line := "Rent check · " + r.dueClock(failed) + " · " + protocol.Deref(failed.Line)
	r.awaitUnread("after a failed run", 3, line)
	r.restart()
	r.reconnect()
	r.awaitUnread("after a restart", 3, line)
	r.settles()
	r.awaitUnread("after the user settled the turn", 0, line)
}

func TestABotWhoseChatTheUserLooksAtHasNothingUnread(t *testing.T) {
	r, _ := askingBot(t)
	r.talk("hello", "Two renew this month.")
	r.awaitUnread("after a reply", 1, "Two renew this month.")
	showApp(r.app, true)
	watchChat(t, r.app, string(r.bot.SessionID), "screen-1", nil)
	r.awaitUnread("once the user looked", 0, "Two renew this month.")
	r.talk("and next month?", "Three renew.")
	r.awaitUnread("after a reply that the user saw", 0, "Three renew.")
}

func TestAPhoneListsABotsChatWithItsUnreadMessagesAndTheTimeOfTheLast(t *testing.T) {
	r, _ := askingBot(t)
	phone, listed := welcomedPhone(t, r.world, r.app.SelectedProfile())
	shows := func(unread int) *time.Time {
		t.Helper()
		for {
			at := slices.IndexFunc(listed, func(s homegateway.HomeGatewaySession) bool { return s.ID == string(r.bot.SessionID) })
			if at >= 0 && protocol.Deref(listed[at].Unread) == unread && (listed[at].LastLineAt == nil) == (unread == 0) {
				return listed[at].LastLineAt
			}
			listed = phone.sessions()
		}
	}
	shows(0)
	r.talk("hello", "Two renew this month.")
	at := r.awaitUnread("after a reply", 1, "Two renew this month.")
	if got := shows(1).UTC().Format(time.RFC3339); got != at {
		t.Errorf("the phone has the time %s, want the app's, %s", got, at)
	}

	phone.watchCourier(string(r.bot.SessionID), "open-chat", nil)
	r.awaitUnread("once the user opened the chat on the phone", 0, "Two renew this month.")
	r.talk("and next month?", "Three renew.")
	r.awaitUnread("after a reply that the user saw on the phone", 0, "Three renew.")
	phone.send(homegateway.HomeGatewayCourierClose{Cmd: "courier_close", Courier: "open-chat"})
	r.talk("and in March?", "None renew.")
	r.awaitUnread("after a reply once the chat was left", 1, "None renew.")
}

func TestAMessageThatTheUserSawStaysSeenWhenTheyLeaveTheChatAtOnce(t *testing.T) {
	r, _ := askingBot(t)
	phone, _ := welcomedPhone(t, r.world, r.app.SelectedProfile())
	chat := string(r.bot.SessionID)
	phone.watchCourier(chat, "open-chat", nil)
	phone.readChat(homegateway.HomeGatewayChatRows{SessionID: chat})
	kept := r.PauseAt(pausepoint.BotRowKept)
	r.talk("hello", "Two renew this month.")
	kept.Await()
	phone.send(homegateway.HomeGatewayCourierClose{Cmd: "courier_close", Courier: "open-chat"})
	phone.readChat(homegateway.HomeGatewayChatRows{SessionID: chat})
	kept.Release()
	r.awaitSettled("after a reply that the user saw", "Two renew this month.")
	r.talk("and next month?", "Three renew.")
	r.awaitUnread("after a reply once the chat was left", 1, "Three renew.")
}
