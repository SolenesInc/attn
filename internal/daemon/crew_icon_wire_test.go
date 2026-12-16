package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

func setCrewIcon(t *testing.T, cli *client.Client, member, icon string) (*protocol.CrewMember, error) {
	t.Helper()
	return cli.CrewSetMessage(protocol.CrewSetMessage{Member: member, Icon: protocol.Ptr(icon)})
}

func TestACrewMemberKeepsTheIconItWasGivenUntilItIsCleared(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()
	chief := profileChief(t, w)

	for _, step := range []struct{ member, icon, want string }{
		{chief.ID, "🦉", "🦉"},
		{"keel", " Spark ", "spark"},
		{"alder", "👩🏽‍🚀", "👩🏽‍🚀"},
	} {
		set, err := setCrewIcon(t, cli, step.member, step.icon)
		if err != nil {
			t.Fatalf("set %s's icon to %q: %v", step.member, step.icon, err)
		}
		if got := protocol.Deref(set.Icon); got != step.want {
			t.Errorf("set %s's icon to %q answered %q, want %q", step.member, step.icon, got, step.want)
		}
		if got := protocol.Deref(crewRosterMember(t, cli, step.member).Icon); got != step.want {
			t.Errorf("roster %s icon = %q, want %q", step.member, got, step.want)
		}
	}

	for _, refused := range []string{"owl", "ab🦉", "sun"} {
		_, err := setCrewIcon(t, cli, "keel", refused)
		crewErrorContains(t, err, "is not an icon", "layers")
	}
	if got := protocol.Deref(crewRosterMember(t, cli, "keel").Icon); got != "spark" {
		t.Errorf("a refused icon left keel with %q, want spark", got)
	}

	if _, err := setCrewIcon(t, cli, "keel", ""); err != nil {
		t.Fatalf("clear keel's icon: %v", err)
	}
	if got := crewRosterMember(t, cli, "keel").Icon; got != nil {
		t.Errorf("a cleared icon left keel with %q, want none", *got)
	}
	_, err := cli.CrewSetMessage(protocol.CrewSetMessage{Member: "keel", Icon: protocol.Ptr("🦉"), Home: protocol.Ptr(w.Path("elsewhere"))})
	crewErrorContains(t, err, "--home is a change of its own")
}

func TestHomeGatewayShowsEachCrewMembersIcon(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	chief := profileChief(t, w)
	for member, icon := range map[string]string{chief.ID: "🦉", "keel": "bug"} {
		if _, err := setCrewIcon(t, cli, member, icon); err != nil {
			t.Fatal(err)
		}
	}
	keel := startCrew(t, cli, "keel", "")
	w.Launched(string(keel.SessionID))

	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.hello(homegateway.APIVersion)
	frame := phone.sessionsFrameUntil(func(homegateway.HomeGatewaySessions) bool { return true })

	if session, ok := sessionOfMember(frame, "keel"); !ok || protocol.Deref(session.CrewMemberIcon) != "bug" {
		t.Errorf("Keel's session = %+v, want it marked with the bug icon", session)
	}
	between := map[string]*string{}
	for _, member := range frame.CrewBetweenSessions {
		between[member.CrewMember] = member.CrewMemberIcon
	}
	if got := protocol.Deref(between[chief.ID]); got != "🦉" {
		t.Errorf("the Chief between sessions has icon %q, want 🦉", got)
	}
	if got, listed := between["trellis"]; !listed || got != nil {
		t.Errorf("Trellis between sessions is listed %t with icon %v, want it listed with none", listed, got)
	}

	if _, err := setCrewIcon(t, cli, chief.ID, ""); err != nil {
		t.Fatal(err)
	}
	phone.sessionsFrameUntil(func(frame homegateway.HomeGatewaySessions) bool {
		for _, member := range frame.CrewBetweenSessions {
			if member.CrewMember == chief.ID {
				return member.CrewMemberIcon == nil
			}
		}
		return false
	})
}
