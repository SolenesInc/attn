package main_test

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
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

func newBroutPost(t *testing.T, address, body string) *http.Request {
	t.Helper()
	request, err := http.NewRequest(http.MethodPost, "http://"+address+"/v1/systemone", strings.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Content-Type", "application/json")
	return request
}

func postBrout(t *testing.T, address, body string) (int, []byte) {
	t.Helper()
	return sendBrout(t, newBroutPost(t, address, body))
}

func sendBrout(t *testing.T, request *http.Request) (int, []byte) {
	t.Helper()
	res, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatalf("POST /v1/systemone at %s: %v", request.Host, err)
	}
	defer res.Body.Close()
	answer, _ := io.ReadAll(res.Body)
	return res.StatusCode, answer
}

type keptAliveConnection struct {
	conn   net.Conn
	reader *bufio.Reader
}

func dialBrout(t *testing.T, address string) *keptAliveConnection {
	t.Helper()
	conn, err := net.Dial("tcp", address)
	if err != nil {
		t.Fatalf("dial brout's endpoint at %s: %v", address, err)
	}
	t.Cleanup(func() { conn.Close() })
	return &keptAliveConnection{conn: conn, reader: bufio.NewReader(conn)}
}

func (c *keptAliveConnection) post(t *testing.T, body string) (int, []byte) {
	t.Helper()
	request := newBroutPost(t, c.conn.RemoteAddr().String(), body)
	if err := request.Write(c.conn); err != nil {
		t.Fatalf("POST /v1/systemone on a kept-alive connection to %s: %v", c.conn.RemoteAddr(), err)
	}
	res, err := http.ReadResponse(c.reader, request)
	if err != nil {
		t.Fatalf("POST /v1/systemone on a kept-alive connection to %s: %v", c.conn.RemoteAddr(), err)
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

func typeSafeDocument(url, key string) string {
	return fmt.Sprintf("routing = [\"typesafe/jev-latest\"]\n\n[providers.typesafe]\nbase_url = %q\napi_key = %q\n", url, key)
}

func noRoutingDocument(url string) string {
	return fmt.Sprintf("routing = []\n\n[providers.typesafe]\nbase_url = %q\napi_key = true\n", url)
}

func applyBroutAt(s *testworld.Stack, document string) testworld.Result {
	s.T.Helper()
	return s.Run(testworld.Invocation{Args: []string{"brout", "apply", "-"}, Stdin: document})
}

func requireApplied(t *testing.T, applied testworld.Result) {
	t.Helper()
	requireStdout(t, applied, "applied; the next decision uses it")
}

func tryApplyBroutOverTheWire(app *testworld.Peer, document string) protocol.BroutResultMessage {
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.BroutApplyMessage{Cmd: protocol.CmdBroutApply, RequestID: protocol.Ptr(requestID), Document: document, Format: protocol.BroutFormatToml},
		protocol.EventBroutResult, func(m protocol.BroutResultMessage) bool { return m.RequestID == requestID })
}

func applyBroutOverTheWire(t *testing.T, app *testworld.Peer, document string) {
	t.Helper()
	if answer := tryApplyBroutOverTheWire(app, document); !answer.Success {
		t.Fatalf("brout_apply over the wire: %s", protocol.Deref(answer.Error))
	}
}

func lastTypeSafeKey(typesafe *testworld.SystemOne) string {
	calls := typesafe.Calls()
	if len(calls) == 0 {
		return ""
	}
	return calls[len(calls)-1].Authorization
}

func TestAHomeWithoutCertificatesStartsAndAsksAProviderThatNeedsNone(t *testing.T) {
	t.Parallel()
	typesafe := testworld.StartSystemOne(t)
	home := testworld.NewStack(t, testworld.WithoutAgentKit())
	nowhere := home.Path("no-certificates")
	home.Vars = append(home.Vars, "SSL_CERT_FILE="+nowhere, "SSL_CERT_DIR="+nowhere)
	home.Start()
	app := home.App()
	requireApplied(t, applyBroutAt(home, typeSafeDocument(typesafe.URL, "key-of-the-home")))
	typesafe.Choose(map[string]string{"next": "refund"})
	if status := askBrout(t, awaitBroutServing(t, app)); status != http.StatusOK {
		t.Fatalf("a decision by a provider without TLS = %d, want 200", status)
	}
}

func TestAnOutpostForwardsBroutsAPIToItsHome(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t, testworld.WithoutAgentKit()), testworld.NewStack(t, testworld.WithoutAgentKit())
	typesafe := testworld.StartSystemOne(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	const homeKey, outpostKey = "ts-endpoint-6d2b9e", "ts-outpost-applied-5e8c2a"
	remote := outpost.App()
	if state := remote.Initial.Settings[setting.BroutState.Key]; !strings.HasPrefix(fmt.Sprint(state), "off: no routing entry at ") {
		t.Errorf("with no brout document at the home, the outpost's brout.state is %q, want off because the home has no routing entry", state)
	}
	requireApplied(t, applyBroutAt(home, typeSafeDocument(typesafe.URL, homeKey)))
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

	t.Run("a 1 MiB request passes, also one that waits for 100 Continue as curl's do", func(t *testing.T) {
		large := strings.Repeat("the refund is late. ", (1<<20)/20+1)
		request := newBroutPost(t, served.address, broutRequest(large))
		request.Header.Set("Expect", "100-continue")
		if status, body := sendBrout(t, request); status != http.StatusOK || len(body) == 0 {
			t.Fatalf("a 1 MiB request at the outpost answered %d %s", status, body)
		}
		calls := typesafe.Calls()
		var state string
		if err := json.Unmarshal(calls[len(calls)-1].Request.State, &state); err != nil || state != large {
			t.Errorf("TypeSafe got a state of %d bytes, want the %d the outpost's caller sent", len(state), len(large))
		}
	})

	t.Run("with the home unreachable, the outpost answers 503 with brout's unavailable error, naming the home, on a connection kept alive across the outage", func(t *testing.T) {
		kept := dialBrout(t, served.address)
		if status, body := kept.post(t, broutRequest("a refund is late")); status != http.StatusOK {
			t.Fatalf("before the home went away, the outpost answered %d %s", status, body)
		}
		mark := remote.EventCount()
		disconnectOutpost(pair)
		mark = awaitOutpostSettingSince(remote, mark, "off")
		status, body := kept.post(t, broutRequest("a refund is late"))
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
		if status, body := kept.post(t, broutRequest("a refund is late")); status != http.StatusOK {
			t.Errorf("after the home came back, the outpost answered %d %s", status, body)
		}
	})

	t.Run("a home serving with its own key forwards to the home it joins", func(t *testing.T) {
		joining := testworld.NewStack(t, testworld.WithoutAgentKit())
		own := testworld.StartSystemOne(t)
		joining.Start()
		requireApplied(t, applyBroutAt(joining, typeSafeDocument(own.URL, "ts-own-key-41c7")))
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

	t.Run("attn brout on the outpost shows and applies the home's document", func(t *testing.T) {
		requireApplied(t, applyBroutAt(outpost, typeSafeDocument(typesafe.URL, outpostKey)))
		shown := home.Attn("brout", "show")
		if shown.Code != 0 || !strings.Contains(shown.Stdout, "base_url = "+fmt.Sprintf("%q", typesafe.URL)) || !strings.Contains(shown.Stdout, "api_key = true") || strings.Contains(shown.Stdout, outpostKey) {
			t.Fatalf("attn brout show at the home after the outpost applied: %+v", shown)
		}
		if fromOutpost := outpost.Attn("brout", "show"); fromOutpost.Stdout != shown.Stdout {
			t.Errorf("attn brout show on the outpost printed\n%s\nwant the home's\n%s", fromOutpost.Stdout, shown.Stdout)
		}
		tested := outpost.Attn("brout", "test")
		if tested.Code != 0 || !strings.HasPrefix(tested.Stdout, "typesafe/jev-latest  answered 200 in ") {
			t.Errorf("attn brout test on the outpost: %+v", tested)
		}
		if status := askBrout(t, served.address); status != http.StatusOK || lastTypeSafeKey(typesafe) != "Bearer "+outpostKey {
			t.Errorf("after the outpost applied, its endpoint answered %d through %q, want the key it applied", status, lastTypeSafeKey(typesafe))
		}
		refused := tryApplyBroutOverTheWire(remote, fmt.Sprintf("routing = [\"gatewy/jev-latest\"]\n\n[providers.typesafe]\nbase_url = %q\napi_key = true\n", typesafe.URL))
		if want := `routing entry "gatewy/jev-latest" names provider "gatewy", which has no [providers.gatewy] section`; refused.Success || protocol.Deref(refused.Field) != "routing[0]" || protocol.Deref(refused.Error) != want {
			t.Errorf("a refused brout_apply from the outpost's app answered field %q error %q, want routing[0] and %q", protocol.Deref(refused.Field), protocol.Deref(refused.Error), want)
		}
	})

	t.Run("emptying the home's routing list closes the outpost's listener", func(t *testing.T) {
		mark := remote.EventCount()
		requireApplied(t, applyBroutAt(home, noRoutingDocument(typesafe.URL)))
		awaitBroutStateIs(t, remote, mark, "off: no routing entry at "+homeName)
		if conn, err := net.Dial("tcp", served.address); err == nil {
			conn.Close()
			t.Errorf("the outpost's endpoint at %s still accepts connections", served.address)
		}
	})

	t.Run("a home with no routing entry that joins says its new home has none", func(t *testing.T) {
		keyless := testworld.NewStack(t, testworld.WithoutAgentKit())
		keyless.Start()
		app := keyless.App()
		if state := app.Initial.Settings[setting.BroutState.Key]; state != "off: no routing entry" {
			t.Fatalf("a home with no brout document has brout.state %q", state)
		}
		mark := app.EventCount()
		pair.Enroll("keyless", "keyless", keyless)
		awaitBroutStateIs(t, app, mark, "off: no routing entry at "+homeName)
	})

	home.Stop()
	outpost.Stop()
	if held := filesHolding(t, outpost.Dir, homeKey, outpostKey); len(held) != 0 {
		t.Errorf("the outpost holds a key of the home's brout document in %v", held)
	}
}
