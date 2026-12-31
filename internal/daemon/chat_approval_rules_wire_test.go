package daemon_test

import (
	"fmt"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// shownChoices renders a waiting card's choices as the app does: 0 keeps a command exact, k its first k words plus " *".
func shownChoices(row chatRow) [][]string {
	var shown [][]string
	for _, choice := range row.Approval.Choices {
		var patterns []string
		for c, keep := range choice {
			pattern := strings.Join(row.Approval.Commands[c], " ")
			if keep > 0 {
				pattern = strings.Join(row.Approval.Commands[c][:keep], " ") + " *"
			}
			if !slices.Contains(patterns, pattern) {
				patterns = append(patterns, pattern)
			}
		}
		shown = append(shown, patterns)
	}
	return shown
}

func requireOffered(t *testing.T, row chatRow, patterns ...string) {
	t.Helper()
	if !slices.ContainsFunc(shownChoices(row), func(c []string) bool { return slices.Equal(c, patterns) }) {
		t.Fatalf("the card for %q offers %q, want %q among them", row.Subject, shownChoices(row), patterns)
	}
}

func approveLasting(app *testworld.Peer, session, call, choice string, patterns ...string) protocol.ChatResultMessage {
	app.T.Helper()
	request := uuid.NewString()
	return talkToChat(app, request, protocol.ChatApproveMessage{Cmd: protocol.CmdChatApprove, RequestID: request, SessionID: protocol.SessionID(session), Call: call, Choice: protocol.ChatApprovalChoice(choice), Patterns: patterns})
}

func approvalRules(t *testing.T, app *testworld.Peer) []protocol.ApprovalRule {
	t.Helper()
	request := uuid.NewString()
	listed := talkToChat(app, request, protocol.ApprovalRulesMessage{Cmd: protocol.CmdApprovalRules, RequestID: request})
	requireTalked(t, "approval_rules", listed)
	return listed.Rules
}

func revokeRule(app *testworld.Peer, id string) protocol.ChatResultMessage {
	app.T.Helper()
	request := uuid.NewString()
	return talkToChat(app, request, protocol.ApprovalRuleRevokeMessage{Cmd: protocol.CmdApprovalRuleRevoke, RequestID: request, ID: id})
}

func requireHeardAllowed(t *testing.T, w *world, fake approvalFake, what string) {
	t.Helper()
	if got := fake.heard(t, w); !got.allowed || got.cancelled {
		t.Fatalf("%s: the agent heard %+v, want its call allowed", what, got)
	}
}

func requireAllowedBy(t *testing.T, row chatRow, rule protocol.ApprovalRule) {
	t.Helper()
	got := row.Approval
	if got.State != "allowed" || got.Choice != "" || got.Rule == nil || *got.Rule != rule {
		t.Fatalf("the call to %q shows %+v, want it allowed with no answer by %+v", row.Subject, *got, rule)
	}
}

func approvalFakeOf(name fakeagent.Harness) approvalFake {
	i := slices.IndexFunc(approvalFakes(), func(f approvalFake) bool { return f.harness == name })
	return approvalFakes()[i]
}

func TestAfterAlwaysOnGitPushAnotherPushRunsWithNoCardNamingTheRuleAndAPushWithAnRmWaits(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session, screen := approvingChat(t, w, app, fake)

			push := awaitHeld(t, w, app, fake, screen, session, "git push origin main")
			requireOffered(t, push, "git push *")
			requireTalked(t, "always", approveLasting(app, session, push.ID, "always", "git push *"))
			requireHeardAllowed(t, w, fake, "after always")
			answered := screen.awaitRow(func(r chatRow) bool { return r.ID == push.ID && r.Approval.State != "waiting" })
			made := answered.Approval.Rule
			if answered.Approval.Choice != "always" || made == nil || made.Tool != "shell" || made.Pattern != "git push *" || made.Scope != protocol.ApprovalRuleScopeAlways || string(made.MadeIn) != session {
				t.Fatalf("the answered push shows %+v, want it allowed always with the rule it made", *answered.Approval)
			}

			other := askedAbout(t, w, app, fake, screen, session, "git push origin other")
			requireHeardAllowed(t, w, fake, "git push origin other")
			requireAllowedBy(t, other, *made)

			compound := awaitHeld(t, w, app, fake, screen, session, "git push x && rm y")
			if want := [][]string{{"rm", "y"}}; fmt.Sprint(compound.Approval.Commands) != fmt.Sprint(want) {
				t.Fatalf("the card for the push with an rm offers patterns for %q, want only the rm no rule covers, %q", compound.Approval.Commands, want)
			}
		})
	}
}

func TestOnlySessionOrAlwaysOnACardMakesARuleAndRevokingItBringsTheCardBack(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			session, screen := approvingChat(t, w, app, fake)

			first := awaitHeld(t, w, app, fake, screen, session, "git status -s")
			for _, patterns := range [][]string{{"rm *"}, {"git *", "rm *"}, nil} {
				if r := approveLasting(app, session, first.ID, "always", patterns...); r.Success {
					t.Fatalf("always with %q, a choice the card does not offer, succeeded; want it refused", patterns)
				}
			}
			requireTalked(t, "now", approveLasting(app, session, first.ID, "now"))
			requireHeardAllowed(t, w, fake, "after now")
			if rules := approvalRules(t, app); len(rules) != 0 {
				t.Fatalf("after refused patterns and now the profile has rules %+v, want none", rules)
			}

			second := awaitHeld(t, w, app, fake, screen, session, "git status -s")
			requireOffered(t, second, "git status *")
			requireTalked(t, "always", approveLasting(app, session, second.ID, "always", "git status *"))
			requireHeardAllowed(t, w, fake, "after always")
			rules := approvalRules(t, app)
			if len(rules) != 1 || rules[0].Tool != "shell" || rules[0].Pattern != "git status *" || rules[0].Scope != protocol.ApprovalRuleScopeAlways || string(rules[0].MadeIn) != session || rules[0].ID == "" || rules[0].MadeAt == "" {
				t.Fatalf("after always the profile has rules %+v, want the one git status * rule", rules)
			}
			requireAllowedBy(t, askedAbout(t, w, app, fake, screen, session, "git status"), rules[0])
			requireHeardAllowed(t, w, fake, "git status under the rule")

			elsewhere := w.AppOn(string(createProfile(app, "Elsewhere").ID))
			if listed := approvalRules(t, elsewhere); len(listed) != 0 {
				t.Fatalf("another profile lists rules %+v, want none", listed)
			}
			if r := revokeRule(elsewhere, rules[0].ID); r.Success {
				t.Fatal("another profile revoked the rule, want it refused")
			}
			requireTalked(t, "revoke", revokeRule(app, rules[0].ID))
			if left := approvalRules(t, app); len(left) != 0 {
				t.Fatalf("after the revoke the profile has rules %+v, want none", left)
			}
			awaitHeld(t, w, app, fake, screen, session, "git status")
		})
	}
}

func TestAnAlwaysRuleHoldsInEveryChatOfItsProfileAndInNoChatOfAnother(t *testing.T) {
	for _, fake := range approvalFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.App()
			first, firstScreen := approvingChat(t, w, app, fake)
			asked := awaitHeld(t, w, app, fake, firstScreen, first, "make test")
			requireOffered(t, asked, "make test *")
			requireTalked(t, "always", approveLasting(app, first, asked.ID, "always", "make test *"))
			requireHeardAllowed(t, w, fake, "after always")
			rules := approvalRules(t, app)

			second, secondScreen := approvingChat(t, w, app, fake)
			requireAllowedBy(t, askedAbout(t, w, app, fake, secondScreen, second, "make test"), rules[0])
			requireHeardAllowed(t, w, fake, "make test in another chat of the profile")

			elsewhere := w.AppOn(string(createProfile(app, "Elsewhere").ID))
			third, thirdScreen := approvingChat(t, w, elsewhere, fake)
			awaitHeld(t, w, elsewhere, fake, thirdScreen, third, "make test")
		})
	}
}

func TestASessionRuleHoldsOnlyInItsSessionThroughAHarnessSwitchAndARestartAndEndsWithIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	claude, codex := approvalFakeOf(fakeagent.Claude), approvalFakeOf(fakeagent.Codex)
	session, screen := approvingChat(t, w, app, claude)
	asked := awaitHeld(t, w, app, claude, screen, session, "ls -la")
	requireOffered(t, asked, "ls *")
	requireTalked(t, "this session", approveLasting(app, session, asked.ID, "session", "ls *"))
	requireHeardAllowed(t, w, claude, "after this session")
	rules := approvalRules(t, app)
	if len(rules) != 1 || rules[0].Scope != protocol.ApprovalRuleScopeSession || string(rules[0].MadeIn) != session || rules[0].Pattern != "ls *" {
		t.Fatalf("after this session the profile has rules %+v, want one ls * rule of %s", rules, session)
	}

	other, otherScreen := approvingChat(t, w, app, claude)
	waiting := awaitHeld(t, w, app, claude, otherScreen, other, "ls -la")
	requireTalked(t, "now in the other chat", approveLasting(app, other, waiting.ID, "now"))
	requireHeardAllowed(t, w, claude, "the other chat's now")

	switchTo(t, app, session, "switch-1", fakeagent.Codex, "gpt-6.2-astra")
	requireAllowedBy(t, askedAbout(t, w, app, codex, screen, session, "ls src"), rules[0])
	requireHeardAllowed(t, w, codex, "ls src on Codex")

	w.restart()
	app = w.App()
	screen = watchChat(t, app, session, "screen-after-restart", nil)
	requireAllowedBy(t, askedAbout(t, w, app, codex, screen, session, "ls docs"), rules[0])
	requireHeardAllowed(t, w, codex, "ls docs after the restart")

	if closed := closeFromApp(app, session); !closed.Accepted {
		t.Fatalf("closing %s: %s", session, protocol.Deref(closed.Error))
	}
	if left := approvalRules(t, app); len(left) != 0 {
		t.Fatalf("after its session closed the profile has rules %+v, want none", left)
	}
}

func TestACallAnACPAgentGivesNoKindOffersNoLastingChoiceSoNoRuleCoversEveryUnnamedTool(t *testing.T) {
	codex := approvalFakeOf(fakeagent.Codex)
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session, screen := approvingChat(t, w, app, codex)
	request := uuid.NewString()
	requireTalked(t, "a send", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "ask other publish the page"}))
	w.AwaitACPRead(acpPrompt)
	call := screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" && r.Approval != nil })
	if call.Approval.State != "waiting" || len(call.Approval.Choices) != 0 {
		t.Fatalf("a call of kind other shows %+v, want it waiting with no lasting choice", *call.Approval)
	}
	for _, choice := range []string{"session", "always"} {
		if r := approveLasting(app, session, call.ID, choice, ""); r.Success {
			t.Fatalf("%s on a call of kind other succeeded, want it refused", choice)
		}
	}
	if rules := approvalRules(t, app); len(rules) != 0 {
		t.Fatalf("the profile has rules %+v after answers on a call of kind other, want none", rules)
	}
}
