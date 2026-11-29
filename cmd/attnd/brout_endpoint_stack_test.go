package main_test

import (
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
	"github.com/victorarias/brout/decision"
)

type broutServed struct{ address, forwardingTo string }

func broutServing(settings map[string]interface{}) (broutServed, bool) {
	state, _ := settings[setting.BroutState.Key].(string)
	serving, ok := strings.CutPrefix(state, "serving ")
	if !ok {
		return broutServed{}, false
	}
	address, home, _ := strings.Cut(serving, ", forwarding to ")
	return broutServed{address: address, forwardingTo: home}, true
}

// awaitBroutState waits for settings that done accepts in the frames from mark on, and in the
// initial settings when mark is 0.
func awaitBroutState(t *testing.T, app *testworld.Peer, mark int, done func(map[string]interface{}) bool) {
	t.Helper()
	if mark == 0 && done(app.Initial.Settings) {
		return
	}
	testworld.AwaitSince(app, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return done(m.Settings) })
}

func awaitBroutStateIs(t *testing.T, app *testworld.Peer, mark int, state string) {
	t.Helper()
	awaitBroutState(t, app, mark, func(settings map[string]interface{}) bool { return settings[setting.BroutState.Key] == state })
}

func awaitBroutServed(t *testing.T, app *testworld.Peer, mark int, forwarding bool) broutServed {
	t.Helper()
	var served broutServed
	awaitBroutState(t, app, mark, func(settings map[string]interface{}) bool {
		var ok bool
		served, ok = broutServing(settings)
		return ok && (served.forwardingTo != "") == forwarding
	})
	return served
}

func awaitBroutServing(t *testing.T, app *testworld.Peer) string {
	t.Helper()
	return awaitBroutServed(t, app, 0, false).address
}

func postBrout(t *testing.T, address, body string) (int, []byte) {
	t.Helper()
	res, err := http.Post("http://"+address+"/v1/systemone", "application/json", strings.NewReader(body))
	if err != nil {
		t.Fatalf("POST /v1/systemone at %s: %v", address, err)
	}
	defer res.Body.Close()
	answer, _ := io.ReadAll(res.Body)
	return res.StatusCode, answer
}

func broutRequest(state string) string {
	encoded, _ := json.Marshal(state)
	return fmt.Sprintf(`{"state": %s, "questions": {"next": {"type": "choice", "criteria": {"refund": "Refund it.", "wait": "Wait."}}}}`, encoded)
}

func askBrout(t *testing.T, address string) int {
	t.Helper()
	status, _ := postBrout(t, address, broutRequest("a refund is late"))
	return status
}

func lastTypeSafeKey(typesafe *testworld.SystemOne) string {
	calls := typesafe.Calls()
	if len(calls) == 0 {
		return ""
	}
	return calls[len(calls)-1].Authorization
}

func TestAnOutpostForwardsBroutsAPIToItsHome(t *testing.T) {
	home, outpost := testworld.NewStack(t, testworld.WithoutAgentKit()), testworld.NewStack(t, testworld.WithoutAgentKit())
	typesafe := home.UseTypeSafe()
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	key := setting.BroutTypeSafeKey.Key
	const homeKey = "ts-endpoint-6d2b9e"
	remote := outpost.App()
	if state := remote.Initial.Settings[setting.BroutState.Key]; !strings.HasPrefix(fmt.Sprint(state), "off: "+key+" is empty at ") {
		t.Errorf("with no key at the home, the outpost's brout.state is %q, want off because the home's key is empty", state)
	}
	requireStdout(t, setSecretFromStdin(home, key, homeKey), key+" = set")
	if status := askBrout(t, awaitBroutServing(t, pair.App)); status != http.StatusOK {
		t.Fatalf("the home's endpoint answered %d", status)
	}

	served := awaitBroutServed(t, remote, 0, true)
	homeName := served.forwardingTo
	if got := outpost.Attn("settings", "get", setting.BroutState.Key); got.Stdout != "serving "+served.address+", forwarding to "+homeName+"\n" {
		t.Errorf("brout.state from the outpost's CLI = %+v", got)
	}

	t.Run("a program on the outpost gets the home's answer, with the home's key", func(t *testing.T) {
		typesafe.Choose(map[string]string{"next": "wait"})
		status, body := postBrout(t, served.address, broutRequest("order 1182 is late"))
		var answer decision.Response
		if err := json.Unmarshal(body, &answer); status != http.StatusOK || err != nil || answer.Model != "typesafe/"+testworld.SystemOneModel || protocol.Deref(answer.Answers["next"].Choice) != "wait" {
			t.Fatalf("POST /v1/systemone at the outpost answered %d %s, want the fake TypeSafe's choice", status, body)
		}
		calls := typesafe.Calls()
		if last := calls[len(calls)-1]; last.Authorization != "Bearer "+homeKey || !strings.Contains(string(last.Request.State), "order 1182") {
			t.Errorf("TypeSafe got %q with the state %s, want the home's key and the outpost caller's state", last.Authorization, last.Request.State)
		}

		res, err := http.Get("http://" + served.address + "/v1/models")
		if err != nil {
			t.Fatal(err)
		}
		defer res.Body.Close()
		var listed struct {
			Models []struct {
				Name string `json:"name"`
			} `json:"models"`
		}
		if err := json.NewDecoder(res.Body).Decode(&listed); err != nil {
			t.Fatal(err)
		}
		var names []string
		for _, m := range listed.Models {
			names = append(names, m.Name)
		}
		if want := []string{"auto", "typesafe/jev-latest"}; !slices.Equal(names, want) {
			t.Errorf("GET /v1/models at the outpost lists %q, want %q", names, want)
		}
	})

	t.Run("a 1 MiB request passes", func(t *testing.T) {
		large := strings.Repeat("the refund is late. ", (1<<20)/20+1)
		if status, body := postBrout(t, served.address, broutRequest(large)); status != http.StatusOK {
			t.Fatalf("a 1 MiB request at the outpost answered %d %s", status, body)
		}
		calls := typesafe.Calls()
		var state string
		if err := json.Unmarshal(calls[len(calls)-1].Request.State, &state); err != nil || state != large {
			t.Errorf("TypeSafe got a state of %d bytes, want the %d the outpost's caller sent", len(state), len(large))
		}
	})

	t.Run("with the home unreachable, the outpost answers 503 with brout's unavailable error, naming the home", func(t *testing.T) {
		mark := remote.EventCount()
		disconnectOutpost(pair)
		mark = awaitOutpostSettingSince(remote, mark, "off")
		status, body := postBrout(t, served.address, broutRequest("a refund is late"))
		var failure struct {
			Detail struct {
				Type    string `json:"error_type"`
				Message string `json:"message"`
			} `json:"detail"`
		}
		err := json.Unmarshal(body, &failure)
		if status != http.StatusServiceUnavailable || err != nil || failure.Detail.Type != "unavailable" || !strings.Contains(failure.Detail.Message, homeName) {
			t.Errorf("with the home unreachable, the outpost answered %d %s, want 503, unavailable, naming %s", status, body, homeName)
		}
		pair.Reconnect()
		stopRetries := home.FireTimers(bridge.RetryTimer)
		defer stopRetries()
		awaitOutpostSettingSince(remote, mark, "bridged")
		if status, body := postBrout(t, served.address, broutRequest("a refund is late")); status != http.StatusOK {
			t.Errorf("after the home came back, the outpost answered %d %s", status, body)
		}
	})

	t.Run("a home serving with its own key forwards to the home it joins", func(t *testing.T) {
		joining := testworld.NewStack(t, testworld.WithoutAgentKit())
		own := joining.UseTypeSafe()
		joining.Start()
		requireStdout(t, setSecretFromStdin(joining, key, "ts-own-key-41c7"), key+" = set")
		app := joining.App()
		awaitBroutServing(t, app)
		mark := app.EventCount()
		pair.Enroll("joining", "joining", joining)
		after := awaitBroutServed(t, app, mark, true)
		if after.forwardingTo != homeName {
			t.Errorf("after joining, the machine serves %+v, want it forwarding to %s", after, homeName)
		}
		owned := len(own.Calls())
		if status := askBrout(t, after.address); status != http.StatusOK || lastTypeSafeKey(typesafe) != "Bearer "+homeKey || len(own.Calls()) != owned {
			t.Errorf("after joining, the endpoint answered %d through %q, want the home's key", status, lastTypeSafeKey(typesafe))
		}
	})

	t.Run("clearing the key at the home closes the outpost's listener", func(t *testing.T) {
		mark := remote.EventCount()
		requireStdout(t, home.Attn("settings", "set", key, ""), key+" = ")
		awaitBroutStateIs(t, remote, mark, "off: "+key+" is empty at "+homeName)
		if conn, err := net.Dial("tcp", served.address); err == nil {
			conn.Close()
			t.Errorf("the outpost's endpoint at %s still accepts connections", served.address)
		}
	})

	t.Run("a keyless home that joins says its new home's key is empty", func(t *testing.T) {
		keyless := testworld.NewStack(t, testworld.WithoutAgentKit())
		keyless.Start()
		app := keyless.App()
		if state := app.Initial.Settings[setting.BroutState.Key]; state != "off: "+key+" is empty" {
			t.Fatalf("a keyless home's brout.state is %q", state)
		}
		mark := app.EventCount()
		pair.Enroll("keyless", "keyless", keyless)
		awaitBroutStateIs(t, app, mark, "off: "+key+" is empty at "+homeName)
	})

	home.Stop()
	outpost.Stop()
	if held := filesHolding(t, outpost.Dir, homeKey); len(held) != 0 {
		t.Errorf("the outpost holds the home's key in %v", held)
	}
}
