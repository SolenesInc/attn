package daemon_test

import (
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func TestPhonePushRulesChooseWhichAgentsNotifyThePhone(t *testing.T) {
	cloud := testworld.StartCloud(t)
	w := &world{World: prepareWorld(t, fakeagent.Claude)}
	t.Setenv(config.CloudURLEnv, cloud.HomeURL)
	w.start()
	app, cli := w.TrustedApp(), w.Client()
	setSetting(t, app, "auto_approve_enabled", "false")
	setSetting(t, app, "asks_enabled", "true")
	setSetting(t, app, "phone_access_enabled", "true")
	testworld.Await(app, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})
	phone := &pushedPhone{t: t, cloud: cloud, phone: testworld.NewPhone(t, cloud, "iPhone")}
	sock := phone.pair(app, pairHybrid)
	sock.RegisterForPush()
	if rules := phone.welcome.PushPrefs.Rules; rules == nil || rules.Notify != homegateway.HomeGatewayPushNotifyAll || !rules.AsksAlways {
		t.Fatalf("welcome push rules = %+v, want every role with asks always on", rules)
	}

	preferences := *loadDelegationPreferences(app).Preferences
	preferences.Enabled, preferences.WorkflowSkillEnabled, preferences.Roles = true, true, loadDelegationPreferences(app).Templates
	if saved := addAttnDelegationRoles(app, preferences); !saved.Success {
		t.Fatalf("adding roles: %+v", saved)
	}
	callerCwd := registerDelegationCaller(t, w, cli, "caller")
	message := delegateFrom("caller", callerCwd, "Build it", fakeagent.Claude)
	message.Role = protocol.Ptr("builder")
	delegated, err := cli.Delegate(message)
	if err != nil {
		t.Fatal(err)
	}
	builder := string(delegated.SessionID)
	w.Launched(builder)
	ask := func(session, subject string) {
		t.Helper()
		if _, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\n"+subject+"\n- [ ] Yes\n- [ ] No\n:::\n", "", callerCwd); err != nil {
			t.Fatalf("%s asks: %v", session, err)
		}
	}

	beforeRules := len(app.Log())
	onlyBuilders := homegateway.HomeGatewayPushRules{Notify: homegateway.HomeGatewayPushNotifyRoles, Roles: []string{"builder"}}
	sock.Send(homegateway.HomeGatewayPushPrefsSet{Cmd: "push_prefs_set", RequestID: "only-builders", Rules: &onlyBuilders})
	awaitPushPrefsSet(t, sock, "only-builders", func(m homegateway.HomeGatewayPushPrefsEvent) bool {
		rules := m.PushPrefs.Rules
		return rules != nil && rules.Notify == homegateway.HomeGatewayPushNotifyRoles && slices.Equal(rules.Roles, []string{"builder"}) && !rules.AsksAlways
	})
	testworld.AwaitSince(app, beforeRules, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return m.Settings["phone_push.roles"] == "builder" && m.Settings["phone_push.asks_always"] == "off"
	})

	t.Run("a role left out sends nothing and a chosen role pushes", func(t *testing.T) {
		ask("caller", "Ship the caller?")
		ask(builder, "Ship the build?")
		phone.expect("ask", "Ship the build?")
		assertPhonePushSuppressedLog(t, daemonLogOf(t, w), "ask", "caller", phone.phone.PhoneID(), "profile_roles")
	})

	t.Run("asks always notify when that is on, and stops still follow the roles", func(t *testing.T) {
		setSetting(t, app, "phone_push.asks_always", "on")
		awaitPhoneEvent(t, sock, "push_prefs", func(m homegateway.HomeGatewayPushPrefsEvent) bool {
			return m.PushPrefs.Rules != nil && m.PushPrefs.Rules.AsksAlways
		})
		ask("caller", "Caller again?")
		phone.expect("ask", "Caller again?")

		session, agent, owed := owingIdleAgent(t, w, app, cli)
		userRunStops(app, agent, settleFromApp(app, owed), "anything to land?", "Should I land this? <!-- attn:state=waiting_input -->")
		ask(builder, "Barrier after the stop?")
		phone.expect("ask", "Barrier after the stop?")
		assertPhonePushSuppressedLog(t, daemonLogOf(t, w), "waiting", session, phone.phone.PhoneID(), "profile_roles")
	})

	t.Run("none sends nothing, and an agent's own bell overrides it", func(t *testing.T) {
		setSetting(t, app, "phone_push.roles", "none")
		setSetting(t, app, "phone_push.asks_always", "off")
		ask(builder, "Build with none?")
		bell := testworld.Request(app, protocol.SessionPushBellSetMessage{
			Cmd: protocol.CmdSessionPushBellSet, RequestID: "caller-all",
			SessionID: "caller", Level: protocol.PhonePushLevelAll,
		}, protocol.EventSessionPushBellSetResult, func(m protocol.SessionPushBellSetResultMessage) bool { return m.RequestID == "caller-all" })
		if !bell.Success {
			t.Fatalf("session_push_bell_set: %s", protocol.Deref(bell.Error))
		}
		ask("caller", "Caller with its bell?")
		phone.expect("ask", "Caller with its bell?")
		assertPhonePushSuppressedLog(t, daemonLogOf(t, w), "ask", builder, phone.phone.PhoneID(), "profile_roles")
	})

	t.Run("the Chief notifies as crew", func(t *testing.T) {
		setSetting(t, app, "phone_push.roles", "crew")
		startConfiguredChief(t, w, cli)
		chief := string(chiefSession(t, cli))
		ask(builder, "Build with crew only?")
		ask(chief, "Chief asks?")
		phone.expect("ask", "Chief asks?")
		assertPhonePushSuppressedLog(t, daemonLogOf(t, w), "ask", builder, phone.phone.PhoneID(), "profile_roles")
	})

	t.Run("an unknown role is refused", func(t *testing.T) {
		if result := trySetSetting(app, "phone_push.roles", "builder,designer"); protocol.Deref(result.Success) {
			t.Fatal("phone_push.roles accepted designer")
		}
	})
}
