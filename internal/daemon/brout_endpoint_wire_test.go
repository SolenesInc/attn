package daemon_test

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"slices"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
	"github.com/victorarias/brout/decision"
)

const broutRequest = `{"state": "The refund for order 1182 is two weeks late.", "questions": {"next": {"type": "choice", "instructions": "What should support do next?", "criteria": {"refund": "Refund the order now.", "wait": "Wait for the carrier."}}}}`

func broutState(w *world) string {
	state, _ := w.App().Initial.Settings["brout.state"].(string)
	return state
}

func servingBrout(t *testing.T, w *world) string {
	t.Helper()
	state := broutState(w)
	address, ok := strings.CutPrefix(state, "serving ")
	if !ok {
		t.Fatalf("brout.state is %q, want serving and its address", state)
	}
	return address
}

func askBrout(t *testing.T, address string) (int, []byte) {
	t.Helper()
	res, err := http.Post("http://"+address+"/v1/systemone", "application/json", strings.NewReader(broutRequest))
	if err != nil {
		t.Fatalf("POST /v1/systemone at %s: %v", address, err)
	}
	defer res.Body.Close()
	body, _ := io.ReadAll(res.Body)
	return res.StatusCode, body
}

func refusesConnections(t *testing.T, address string) {
	t.Helper()
	conn, err := net.Dial("tcp", address)
	if err == nil {
		conn.Close()
		t.Fatalf("%s still accepts connections", address)
	}
	if !errors.Is(err, syscall.ECONNREFUSED) {
		t.Fatalf("dialing %s: %v, want the connection refused", address, err)
	}
}

func TestTheHomeServesBroutsAPIWhileItsRoutingListHasAnEntry(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	if state := broutState(w); state != "off: no routing entry" {
		t.Errorf("with no brout document, brout.state is %q", state)
	}
	typesafe := typeSafeAt(t, w, app)
	typesafe.Choose(map[string]string{"next": "wait"})
	address := servingBrout(t, w)

	status, body := askBrout(t, address)
	var answer decision.Response
	if err := json.Unmarshal(body, &answer); status != http.StatusOK || err != nil || answer.Model != "typesafe/"+testworld.SystemOneModel || protocol.Deref(answer.Answers["next"].Choice) != "wait" {
		t.Fatalf("POST /v1/systemone answered %d %s, want the fake TypeSafe's choice", status, body)
	}
	calls := typesafe.Calls()
	if last := calls[len(calls)-1]; last.Authorization != "Bearer "+typeSafeKey || !strings.Contains(string(last.Request.State), "order 1182") {
		t.Errorf("TypeSafe got %q with the state %s, want the home's key and the caller's state", last.Authorization, last.Request.State)
	}

	res, err := http.Get("http://" + address + "/v1/models")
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
		t.Errorf("GET /v1/models lists %q, want %q", names, want)
	}
}

func TestTheBroutEndpointClosesWhenTheRoutingListEmptiesOrBroutListenGoes(t *testing.T) {
	t.Run("emptying the routing list", func(t *testing.T) {
		w := newWorld(t)
		app := w.App()
		typesafe := typeSafeAt(t, w, app)
		address := servingBrout(t, w)
		applyBrout(t, app, fmt.Sprintf("[providers.typesafe]\nbase_url = %q\napi_key = true\n", typesafe.URL))
		if state := broutState(w); state != "off: no routing entry" {
			t.Errorf("after the routing list emptied, brout.state is %q", state)
		}
		refusesConnections(t, address)
	})
	t.Run("turning brout.listen off", func(t *testing.T) {
		w := newWorld(t)
		app := w.App()
		typeSafeAt(t, w, app)
		address := servingBrout(t, w)
		setSetting(t, app, "brout.listen", "off")
		if state := broutState(w); state != "off: brout.listen is off" {
			t.Errorf("with brout.listen off, brout.state is %q", state)
		}
		refusesConnections(t, address)
	})
}

func TestABroutListenPortAlreadyBoundShowsItsErrorInBroutState(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	typeSafeAt(t, w, app)
	held, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer held.Close()
	setSetting(t, app, "brout.listen", held.Addr().String())
	if state := broutState(w); !strings.HasPrefix(state, "off: listen tcp "+held.Addr().String()) || !strings.Contains(state, "address already in use") {
		t.Errorf("with brout.listen on a bound port, brout.state is %q, want the bind error", state)
	}
}

func TestBroutListenRefusesAnAddressOffLoopback(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	for _, address := range []string{"0.0.0.0:7979", "192.168.1.20:7979", ":7979", "[::]:7979", "127.0.0.1", "example.com:7979"} {
		refused := trySetSetting(app, "brout.listen", address)
		if protocol.Deref(refused.Success) || !strings.Contains(protocol.Deref(refused.Error), "brout.listen must be a loopback address and port") {
			t.Errorf("setting brout.listen to %q answered success=%v error=%q, want it refused", address, protocol.Deref(refused.Success), protocol.Deref(refused.Error))
		}
	}
	for _, address := range []string{"127.0.0.1:7980", "[::1]:7979", "localhost:7979", "off", ""} {
		setSetting(t, app, "brout.listen", address)
	}
}
