package daemon_test

import (
	"encoding/json"
	"os"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// lineWorld has a bot whose chat the user looks at, and the workers that it sends.
type lineWorld struct {
	*routineWorld
}

func newLineWorld(t *testing.T) *lineWorld {
	t.Helper()
	r, _ := askingBot(t)
	if err := os.MkdirAll(r.Path("worker"), 0o755); err != nil {
		t.Fatal(err)
	}
	b := &lineWorld{r}
	b.looks()
	return b
}

func (b *lineWorld) looks() {
	b.t.Helper()
	showApp(b.app, true)
	watchChat(b.t, b.app, string(b.bot.SessionID), "looks", nil)
}

func (b *lineWorld) sends(request protocol.DelegateMessage, kind protocol.SessionKind) (worker protocol.SessionID, seed string) {
	b.t.Helper()
	request.Agent, request.Kind = protocol.Ptr(string(fakeagent.Claude)), protocol.Ptr(kind)
	sent, err := b.cli.Delegate(request)
	if err != nil {
		b.t.Fatal(err)
	}
	return sent.SessionID, sent.SeedID
}

func (b *lineWorld) sendsOff(task string, kind protocol.SessionKind) (worker protocol.SessionID, seed string) {
	b.t.Helper()
	return b.sends(delegateFrom(string(b.bot.SessionID), b.Path("worker"), task, fakeagent.Claude), kind)
}

func (b *lineWorld) plants(title, partOf string) string {
	b.t.Helper()
	planted, err := b.cli.SeedPlant(b.bot.SessionID, title, "Write it to a file.", partOf, "")
	if err != nil {
		b.t.Fatalf("plant %q: %v", title, err)
	}
	return planted.ID
}

// drawn are the bot's messages and its workers' lines, each line as the seed of its request.
func (b *lineWorld) drawn() []string {
	b.t.Helper()
	var drawn []string
	for _, row := range b.rows(b.bot.SessionID) {
		switch {
		case row.Tag == "assistant":
			drawn = append(drawn, row.Text)
		case row.Tag == "card" && row.Screen == "workers":
			var subject struct{ Seed, Session string }
			if err := json.Unmarshal(row.CardSubject, &subject); err != nil || subject.Session != string(b.bot.SessionID) {
				b.t.Fatalf("the line is about %s (%v), want the bot's chat in it", row.CardSubject, err)
			}
			drawn = append(drawn, "line of "+subject.Seed)
		}
	}
	return drawn
}

func (b *lineWorld) requireDrawn(step string, want ...string) {
	b.t.Helper()
	b.settle()
	if got := b.drawn(); !slices.Equal(got, want) {
		b.t.Fatalf("%s, the bot's chat shows %q, want %q", step, got, want)
	}
}

func (b *lineWorld) plot(seed string) protocol.GardenPlotReadMessage {
	b.t.Helper()
	mark := len(b.app.Log())
	b.app.Send(protocol.GardenPlotGetMessage{Cmd: protocol.CmdGardenPlotGet, SeedID: seed})
	return testworld.AwaitSince(b.app, mark, protocol.EventGardenPlotRead, func(m protocol.GardenPlotReadMessage) bool { return m.SeedID == seed })
}

func (b *lineWorld) result(seed string) protocol.SeedResult {
	b.t.Helper()
	results := b.plot(seed).Results
	if len(results) != 1 || results[0].SeedID != seed {
		b.t.Fatalf("the results of %s are %+v, want one", seed, results)
	}
	return results[0]
}

func (b *lineWorld) requireUntold(step, seed string) {
	b.t.Helper()
	if got := b.result(seed); got.ToldAt != nil || protocol.Deref(got.Reader) != b.bot.SessionID {
		b.t.Fatalf("%s, the result is %+v, want the bot yet to tell it", step, got)
	}
}

// closing ends the bot's earlier run and is the one that got the result, up to when the user saw what it said.
func (b *lineWorld) closing(earlier *fakeagent.HeadlessTask, seed, says string) {
	b.t.Helper()
	earlier.Answer("Still at work.")
	run := b.HeadlessTask()
	b.requireUntold("before the bot read its inbox", seed)
	b.elapse(time.Second)
	readInbox(b.t, b.cli, string(b.bot.SessionID), 0)
	b.elapse(time.Second)
	b.requireUntold("before the bot wrote about it", seed)
	mark, before := len(b.app.Log()), b.settledAt()
	run.Answer(says)
	testworld.AwaitSessionSince(b.app, mark, string(b.bot.SessionID), func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && !protocol.Deref(s.TurnOwed) && s.TurnSettledAt != nil && parseTime(b.t, *s.TurnSettledAt).After(before)
	})
	if told, settled := b.toldAt(seed), b.settledAt(); told.Before(before) || settled.Before(told) {
		b.t.Fatalf("the bot told the result at %s, and the user settled its chat at %s and then at %s, want it told between them", told, before, settled)
	}
}

func (b *lineWorld) toldAt(seed string) time.Time {
	b.t.Helper()
	got := b.result(seed)
	if got.ToldAt == nil || protocol.Deref(got.Reader) != b.bot.SessionID {
		b.t.Fatalf("the result is %+v, want it told by the bot", got)
	}
	return parseTime(b.t, *got.ToldAt)
}

func (b *lineWorld) settledAt() time.Time {
	b.t.Helper()
	bot := testworld.AwaitSessionFromConnect(b.App(), string(b.bot.SessionID), func(protocol.Session) bool { return true })
	if bot.TurnSettledAt == nil {
		return time.Time{}
	}
	return parseTime(b.t, *bot.TurnSettledAt)
}

func parseTime(t *testing.T, at string) time.Time {
	t.Helper()
	parsed, err := time.Parse(time.RFC3339Nano, at)
	if err != nil {
		t.Fatal(err)
	}
	return parsed
}

func TestTheLineOfARequestStandsOnceUnderWhatTheBotSaidWhenItsFirstWorkerStarted(t *testing.T) {
	b := newLineWorld(t)
	bot := b.bot.SessionID
	b.talk("hello", "Hello.")
	_, alone := b.sendsOff("Sort the subscriptions", protocol.SessionKindTerminal)
	b.requireDrawn("after a worker started while the bot rested", "Hello.", "line of "+alone)

	jobs := b.plants("Two small jobs", "")
	first := b.plants("Packing list", jobs)
	second := b.plants("Reading list", jobs)
	b.say(bot, "two small jobs")
	run := b.HeadlessTask()
	b.sends(delegateAtSeed(string(bot), b.Path("worker"), first), protocol.SessionKindTerminal)
	b.requireDrawn("while the bot's run goes on", "Hello.", "line of "+alone)
	run.Answer("I've started two workers.")
	b.awaitRow(bot, func(row chatRow) bool { return row.Tag == "card" && row.Text == "Two small jobs" })
	b.sends(delegateAtSeed(string(bot), b.Path("worker"), second), protocol.SessionKindTerminal)
	want := []string{"Hello.", "line of " + alone, "I've started two workers.", "line of " + jobs}
	b.requireDrawn("after both workers of the request started", want...)

	b.restart()
	b.reconnect()
	b.talk("thanks", "Any time.")
	b.requireDrawn("after a restart and another run", append(want, "Any time.")...)
	if seeds := b.plot(jobs).Seeds; len(seeds) != 3 {
		t.Errorf("the plot of the request holds %d seeds after the restart, want it and its two parts", len(seeds))
	}
}

func TestAResultIsToldByTheMessageOfTheRunThatGotItAndAgainAfterTheWorkerComesBack(t *testing.T) {
	for _, kind := range []protocol.SessionKind{protocol.SessionKindTerminal, protocol.SessionKindChat} {
		t.Run(string(kind), func(t *testing.T) {
			b := newLineWorld(t)
			launched := b.NextLaunch()
			worker, seed := b.sendsOff("Sort the subscriptions", kind)
			var goesOn func(says string)
			if kind == protocol.SessionKindTerminal {
				agent := launched()
				agent.Prompted()
				goesOn = func(says string) { agent.Reply(says + " <!-- attn:state=idle -->") }
			} else {
				run := b.HeadlessTask()
				goesOn = func(says string) { run.Answer(says) }
			}
			if results := b.plot(seed).Results; len(results) != 0 {
				t.Fatalf("a seed in work has the results %+v", results)
			}

			b.say(b.bot.SessionID, "how is it going?")
			earlier := b.HeadlessTask()
			b.elapse(time.Second)
			moveDelegationSeed(t, b.cli, string(worker), seed, "harvest", "The subscriptions are sorted.")
			goesOn("The subscriptions are sorted.")
			b.requireUntold("while the bot is in an earlier run", seed)
			b.elapse(time.Second)
			b.closing(earlier, seed, "Your subscriptions are sorted.")

			b.elapse(time.Second)
			b.say(b.bot.SessionID, "sort them by price")
			earlier = b.HeadlessTask()
			if _, err := b.cli.AgentMsg(string(b.bot.SessionID), worker, "They are sorted by price."); err != nil {
				t.Fatal(err)
			}
			b.requireUntold("after the worker wrote again", seed)
			b.elapse(time.Second)
			b.closing(earlier, seed, "They are sorted by price.")

			before := b.toldAt(seed)
			b.restart()
			b.reconnect()
			if after := b.toldAt(seed); !after.Equal(before) {
				t.Errorf("after a restart the result was told at %s, want %s", after, before)
			}
		})
	}
}

func TestAResultThatAWorkerWaitedForIsToldByWhatTheWorkerWritesInItsChat(t *testing.T) {
	b := newLineWorld(t)
	worker, _ := b.sendsOff("Sort the subscriptions", protocol.SessionKindChat)
	run := b.HeadlessTask()
	helper, seed := b.sends(delegateFrom(string(worker), b.Path("worker"), "Read the invoices", fakeagent.Claude), protocol.SessionKindTerminal)
	moveDelegationSeed(t, b.cli, string(helper), seed, "harvest", "The invoices are read.")
	mark := len(b.app.Log())
	run.Answer("The invoices are being read.")
	for range 2 {
		run := b.HeadlessTask()
		if strings.Contains(run.Prompt, "<attn-note") {
			run.Answer(noWords)
			continue
		}
		b.elapse(time.Second)
		readInbox(t, b.cli, string(worker), 0)
		b.elapse(time.Second)
		run.Answer("The invoices list nine subscriptions.")
	}
	turnEnded(b.app, string(worker), mark)
	if got := b.result(seed); got.ToldAt == nil {
		t.Fatalf("the result is %+v, want it told by the worker's message", got)
	}
}

func TestAResultIsTheBotsToTellAfterItsWorkerHandedTheSeedOver(t *testing.T) {
	b := newLineWorld(t)
	first, seed := b.sendsOff("Sort the subscriptions", protocol.SessionKindTerminal)
	second, _ := b.sends(seedHandoverRequest(string(first), b.Path("worker"), seed, "Only the prices are left."), protocol.SessionKindTerminal)
	b.say(b.bot.SessionID, "how is it going?")
	earlier := b.HeadlessTask()
	b.elapse(time.Second)
	moveDelegationSeed(t, b.cli, string(second), seed, "harvest", "The subscriptions are sorted.")
	b.elapse(time.Second)
	b.closing(earlier, seed, "Your subscriptions are sorted.")
}

func TestAResultHasNoReaderAfterTheUserTookTheSeedFromTheWorkerOrTheWorkerWasStopped(t *testing.T) {
	for _, tc := range []struct {
		name string
		ends func(b *lineWorld, worker protocol.SessionID, seed string)
	}{
		{"handed over by the user", func(b *lineWorld, _ protocol.SessionID, seed string) {
			next, _ := b.sends(seedHandoverRequest("", b.Path("worker"), seed, "Only the prices are left."), protocol.SessionKindTerminal)
			moveDelegationSeed(t, b.cli, string(next), seed, "harvest", "The subscriptions are sorted.")
			b.HeadlessTask().Answer(noWords)
		}},
		{"withered after the bot closed the worker", func(b *lineWorld, worker protocol.SessionID, seed string) {
			if _, err := b.cli.AgentClose(string(worker), b.bot.SessionID, "the user said stop"); err != nil {
				t.Fatal(err)
			}
			b.elapse(time.Second)
			moveDelegationSeed(t, b.cli, string(b.bot.SessionID), seed, "wither", "The user does not need it.")
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			b := newLineWorld(t)
			worker, seed := b.sendsOff("Sort the subscriptions", protocol.SessionKindTerminal)
			tc.ends(b, worker, seed)
			if got := b.result(seed); got.Reader != nil || got.ToldAt != nil {
				t.Errorf("the result is %+v, want nobody to read it", got)
			}
		})
	}
}

func TestAResultIsNotToldByAMessageFromBeforeTheBotReadItNorByATurnThatItHides(t *testing.T) {
	b := newLineWorld(t)
	registerSessions(t, b.world, b.cli, "lead")
	bot := string(b.bot.SessionID)
	worker, seed := b.sendsOff("Sort the subscriptions", protocol.SessionKindTerminal)
	b.settle()
	showApp(b.app, false)
	b.settle()
	runs := func(news string, during func(run *fakeagent.HeadlessTask)) {
		t.Helper()
		mark := len(b.app.Log())
		sendAgentMessage(t, b.cli, "lead", bot, news)
		run := b.HeadlessTask()
		b.elapse(time.Second)
		during(run)
		turnEnded(b.app, bot, mark)
		b.elapse(time.Second)
	}

	runs("the build is red", func(run *fakeagent.HeadlessTask) {
		moveDelegationSeed(t, b.cli, string(worker), seed, "harvest", "The subscriptions are sorted.")
		agentOf(t, b.world, b.bot.SessionID).says(t, "The build is red.")
		b.elapse(time.Second)
		readInbox(t, b.cli, bot, 0)
		b.elapse(time.Second)
		run.Answer("Noted.")
	})
	b.requireUntold("after a run whose only message was sent before the bot read the result", seed)

	runs("the build is green", func(run *fakeagent.HeadlessTask) {
		readInbox(t, b.cli, bot, 0)
		if err := b.hides(b.bot.SessionID); err != nil {
			t.Fatalf("hide the turn: %v", err)
		}
		run.Answer("Nothing for the user.")
	})
	b.requireUntold("after a turn that the bot hid", seed)

	before := b.settledAt()
	b.looks()
	testworld.AwaitSessionFromConnect(b.App(), bot, func(s protocol.Session) bool {
		return !protocol.Deref(s.TurnOwed) && s.TurnSettledAt != nil && parseTime(t, *s.TurnSettledAt).After(before)
	})
	b.requireUntold("after the user read the older message", seed)

	b.elapse(time.Second)
	settled := b.settledAt()
	runs("tell the user", func(run *fakeagent.HeadlessTask) { run.Answer("Your subscriptions are sorted.") })
	if told := b.toldAt(seed); !told.After(settled) {
		t.Errorf("the result was told at %s, want after the user settled the older message at %s", told, settled)
	}
}

func TestThePlotTellsWhatItsAgentAskedAndWhoAnsweredAlsoAfterADayAndARestart(t *testing.T) {
	b := sendWorker(t)
	line := &lineWorld{b.routineWorld}
	byBot := b.question()
	note := b.takesQuestion(byBot.ID)
	seed := protocol.Deref(byBot.SeedID)
	if answers := line.plot(seed).Answers; len(answers) != 0 {
		t.Fatalf("an open question is told as the answers %+v", answers)
	}
	agentOf(t, b.world, b.bot.SessionID).answers(t, "ask_answer", map[string]any{"ask": byBot.ID, "answer": "Find renewals", "reason": "Your notes put renewals first."})
	note.Answer(noWords)
	b.requireWorkerReads("Find renewals")
	b.elapse(time.Second)

	byUser := b.question()
	b.takesQuestion(byUser.ID).Answer(noWords)
	b.requirePassedOnce(byUser.ID)
	type told struct{ question, answer, by, reason string }
	want := []told{
		{"What first?", "Find renewals", b.bot.Name, "Your notes put renewals first."},
		{"What first?", "Find renewals", "", ""},
	}
	requireTold := func(step string) {
		t.Helper()
		var got []told
		for _, answer := range line.plot(seed).Answers {
			got = append(got, told{answer.Question, answer.Answer, protocol.Deref(answer.AnsweredBy), protocol.Deref(answer.Reason)})
		}
		if !slices.Equal(got, want) {
			t.Fatalf("%s the plot tells the answers %+v, want %+v", step, got, want)
		}
	}
	requireTold("at once")
	profile := testworld.AwaitSessionFromConnect(b.App(), string(b.bot.SessionID), func(protocol.Session) bool { return true }).ProfileID
	phone := cardPhone{testPhone: connectPhone(t, b.world, "phone", string(profile)), held: map[string]map[string]any{}}
	phone.welcomed()
	phone.watches("bots", map[string]any{"seed": seed, "session": string(b.bot.SessionID)})
	phone.told("attn")
	answers, _ := phone.at("attn", "seeds", seed, "answers").([]any)
	if len(answers) != 2 {
		t.Fatalf("a card on the phone reads the answers %+v, want both", answers)
	}
	if first, _ := answers[0].(map[string]any); first["question"] != "What first?" || first["answer"] != "Find renewals" || first["by"] != b.bot.Name || first["reason"] != "Your notes put renewals first." {
		t.Errorf("a card on the phone reads the bot's answer as %+v", first)
	}
	b.advance(26 * time.Hour)
	requireTold("after a day")
	b.restart()
	b.reconnect()
	requireTold("after a restart")
}
