package main_test

import (
	"net"
	"net/http"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

func broutServing(settings map[string]interface{}) (string, bool) {
	state, _ := settings[setting.BroutState.Key].(string)
	return strings.CutPrefix(state, "serving ")
}

func awaitBroutServing(t *testing.T, app *testworld.Peer) string {
	t.Helper()
	if address, ok := broutServing(app.Initial.Settings); ok {
		return address
	}
	var address string
	testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		served, ok := broutServing(m.Settings)
		address = served
		return ok
	})
	return address
}

func askBrout(t *testing.T, address string) int {
	t.Helper()
	res, err := http.Post("http://"+address+"/v1/systemone", "application/json", strings.NewReader(`{"state": "a refund is late", "questions": {"next": {"type": "choice", "criteria": {"refund": "Refund it.", "wait": "Wait."}}}}`))
	if err != nil {
		t.Fatalf("POST /v1/systemone at %s: %v", address, err)
	}
	res.Body.Close()
	return res.StatusCode
}

func TestAnOutpostServesNoBroutEndpointWhileItsHomeDoes(t *testing.T) {
	home, outpost := testworld.NewStack(t, testworld.WithoutAgentKit()), testworld.NewStack(t, testworld.WithoutAgentKit())
	typesafe := home.UseTypeSafe()
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	held, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer held.Close()
	requireStdout(t, outpost.Attn("settings", "set", setting.BroutListen.Key, held.Addr().String()), held.Addr().String())
	key := setting.BroutTypeSafeKey.Key
	remote := outpost.App()
	requireStdout(t, setSecretFromStdin(home, key, "ts-endpoint-6d2b9e"), key+" = set")

	if status := askBrout(t, awaitBroutServing(t, pair.App)); status != http.StatusOK {
		t.Fatalf("the home's endpoint answered %d", status)
	}
	if calls := typesafe.Calls(); calls[len(calls)-1].Authorization != "Bearer ts-endpoint-6d2b9e" {
		t.Errorf("TypeSafe got %q from the home's endpoint, want the home's key", calls[len(calls)-1].Authorization)
	}
	testworld.Await(remote, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { shown, _ := m.Settings[key].(string); return shown != "" })
	if got := outpost.Attn("settings", "get", setting.BroutState.Key); got.Stdout != "off: this machine is an outpost\n" {
		t.Errorf("brout.state on the outpost = %+v, want off because it is an outpost", got)
	}

	t.Run("a home serving with its own key closes its listener when it joins another home", func(t *testing.T) {
		joining := testworld.NewStack(t, testworld.WithoutAgentKit())
		joining.UseTypeSafe()
		joining.Start()
		requireStdout(t, setSecretFromStdin(joining, key, "ts-own-key-41c7"), key+" = set")
		own := joining.App()
		served := awaitBroutServing(t, own)
		pair.Enroll("joining", "joining", joining)
		testworld.Await(own, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
			return m.Settings[setting.BroutState.Key] == "off: this machine is an outpost"
		})
		if conn, err := net.Dial("tcp", served); err == nil {
			conn.Close()
			t.Errorf("the joined machine's endpoint at %s still accepts connections", served)
		}
	})
}
