package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

func TestHomeGatewayGivesEachDelegatedSessionItsRole(t *testing.T) {
	inProcess(t, needsPhoneStream)
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	preferences := *loadDelegationPreferences(app).Preferences
	preferences.Enabled, preferences.WorkflowSkillEnabled, preferences.Roles = true, true, loadDelegationPreferences(app).Templates
	debugger := preferences.Roles[0]
	debugger.ID, debugger.Builtin, debugger.Name, debugger.Icon = "debugger", nil, "Debugger", "bug"
	preferences.Roles = append(preferences.Roles, debugger)
	if saved := addAttnDelegationRoles(app, preferences); !saved.Success {
		t.Fatalf("adding roles: %+v", saved)
	}
	cwd := registerDelegationCaller(t, w, cli, "caller")
	delegateAs := func(role string) string {
		message := delegateFrom("caller", cwd, "Work as "+role, fakeagent.Claude)
		message.Role = protocol.Ptr(role)
		delegated, err := cli.Delegate(message)
		if err != nil {
			t.Fatal(err)
		}
		w.Launched(string(delegated.SessionID))
		return string(delegated.SessionID)
	}
	builder, custom := delegateAs("builder"), delegateAs("debugger")

	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.hello(homegateway.APIVersion)
	var welcome homegateway.HomeGatewayWelcome
	phone.next("welcome", &welcome)
	roles := map[string]*homegateway.HomeGatewayDelegationRole{}
	for _, session := range phone.sessionsFrameUntil(func(homegateway.HomeGatewaySessions) bool { return true }).Sessions {
		roles[session.ID] = session.DelegationRole
	}

	if got := roles[builder]; got == nil || got.Name != "Builder" || protocol.Deref(got.Builtin) != "builder" {
		t.Errorf("the Builder's role = %+v, want Builder from the builder template", got)
	}
	if got := roles[custom]; got == nil || got.Name != "Debugger" || got.Builtin != nil || protocol.Deref(got.Icon) != "bug" {
		t.Errorf("the Debugger's role = %+v, want Debugger with the bug icon", got)
	}
	if got, listed := roles["caller"]; !listed || got != nil {
		t.Errorf("the session started with no role is listed %t with %+v, want it listed with none", listed, got)
	}
}
