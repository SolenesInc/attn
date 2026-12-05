package daemon_test

import (
	"fmt"
	"github.com/victorarias/attn/internal/protocol"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
)

func TestASectionReadAnswersThatPartOfTheBodyAlone(t *testing.T) {
	s := newSessionTools(t)
	body := "## Goals\nShip retries.\n\n## Decisions\n- D1: Retry twice.\n- D2: Back off 2 s.\n\n## Findings\nThe payment call drops 1 in 50."
	planted, err := s.w.Client().SeedPlant("", "Retry the payment call", body, "", "")
	if err != nil {
		t.Fatal(err)
	}
	for ref, want := range map[string]string{
		"Decisions": "## Decisions\n- D1: Retry twice.\n- D2: Back off 2 s.",
		"find":      "## Findings\nThe payment call drops 1 in 50.",
		"d2":        "## Decisions\n\n- D2: Back off 2 s.",
	} {
		text, failed := s.agent.script(t, "attn_record", fmt.Sprintf("return seed_show({seed: %q, section: %q})", planted.ID, ref))
		said, _ := scriptAnswer(t, text)
		if failed || said != planted.ID+"  Retry the payment call\n\n"+want+"\n" {
			t.Errorf("seed_show with section %q answered\n%s\nwant the seed's id, title and only that part:\n%s", ref, text, want)
		}
	}
	if text, failed := s.agent.script(t, "attn_record", fmt.Sprintf("return seed_show({seed: %q, section: %q})", planted.ID, "Risks")); !failed || !strings.Contains(text, "the parts are: Goals · Decisions D1, D2 · Findings") {
		t.Errorf("seed_show with a section the body lacks answered %s, want a refusal naming the parts", text)
	}
}

func TestARefusedHarvestThatNamesAPullRequestSaysWhatThePullRequestIsFor(t *testing.T) {
	s := newSessionTools(t)
	seed := plantForTools(t, s.w)
	text, failed := s.agent.script(t, "attn_do", fmt.Sprintf("seed_tend({seed: %q});\nseed_harvest({seed: %q, pr: %q, reason: %q})", seed, seed, "https://github.com/acme/shop/pull/42", "Retries landed"))
	if !failed || !strings.Contains(text, "pr_without_when_merged: pr names the pull request whose merge harvests the seed, so it comes only with when_merged") || strings.Contains(text, "seed id") {
		t.Errorf("a harvest naming a pull request without when_merged answered\n%s\nwant the refusal to say pr comes with when_merged", text)
	}
}

func TestAWaitTakesADeadlineInDays(t *testing.T) {
	s := newSessionTools(t)
	seed := plantForTools(t, s.w)
	text, failed := s.agent.script(t, "attn_do", fmt.Sprintf("seed_tend({seed: %q});\nconst set = seed_wait({seed: %q, in: %q, next: %q, stay: true}).seed.wait;\nreturn Math.round((Date.parse(set.deadline) - Date.parse(set.set_at)) / 3600000)", seed, seed, "7d", "Check the retry rate"))
	if said, _ := scriptAnswer(t, text); failed || said != "168" {
		t.Errorf("a wait of 7d answered %s, want a deadline 168 hours after it was set", text)
	}
	if text, failed := s.agent.script(t, "attn_do", fmt.Sprintf("seed_wait({seed: %q, in: %q, next: %q, stay: true})", seed, "soon", "Check")); !failed || !strings.Contains(text, "in takes a positive duration such as 20m, 2h30m or 7d") || strings.Contains(text, "--in") {
		t.Errorf("a wait with no duration answered %s, want a refusal that names the argument in, not a CLI flag", text)
	}
}

func TestASessionRefThatAttnPrintsNamesThatSessionAsATarget(t *testing.T) {
	s := newSessionTools(t)
	other := s.w.Spawn(s.app, fakeagent.Claude, s.w.Path("blog"))
	s.w.Launched(other)
	for _, script := range []string{
		fmt.Sprintf("return agent_msg({target: %q, text: %q}).status", "session:"+other, "The deploy is stopped"),
		fmt.Sprintf("return typeof agent_peek({target: %q})", "session:"+other),
	} {
		if text, failed := s.agent.script(t, "attn_do", script); failed {
			t.Errorf("%s answered %s, want the session the ref names", script, text)
		}
	}
}

func TestACrewMemberLaunchedWithoutTheToolsIsPrimedWithCommandsItCanRun(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()
	app := w.App()
	plain := connectDriver(t, w, "plain-plugin", "plain", map[string]bool{"initial_prompt": true, "resume": true})
	awaitDriverAvailable(app, "plain")
	before := startCrew(t, cli, "Keel", "plain")
	plain.launched()
	setCrew(t, cli, "Keel", protocol.CrewSetMessage{Agent: protocol.Ptr("claude")})
	after := startCrew(t, cli, "Alder", "")
	w.Launched(string(after.SessionID))
	for _, member := range []struct {
		session protocol.SessionID
		tools   bool
	}{{before.SessionID, false}, {after.SessionID, true}} {
		primed, err := cli.CrewPrime(member.session)
		if err != nil {
			t.Fatal(err)
		}
		guidance := protocol.Deref(primed.Guidance)
		if strings.Contains(guidance, "handoff({letter") != member.tools || strings.Contains(guidance, "`attn ") == member.tools {
			t.Errorf("a member launched with the tools %v was primed with %q", member.tools, guidance)
		}
	}
}
