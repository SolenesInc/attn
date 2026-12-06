package daemon_test

import (
	"net/http"
	"slices"
	"strings"
	"testing"

	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAHelloWithoutThisInstancesClientTokenIsRefused(t *testing.T) {
	w := newFsWorld(t)
	anotherInstancesToken := strings.Repeat("0f", 32)
	if anotherInstancesToken == config.ClientToken() {
		t.Fatal("the daemon minted the token chosen to stand for another instance's")
	}
	nativeApp := helloWithToken(nil)
	nativeApp.ClientKind = protocol.ClientKindNativeApp
	nativeApp.BrowserHostToken = protocol.Ptr(config.BrowserHostToken())

	for _, c := range []struct {
		name           string
		hello          protocol.ClientHelloMessage
		namesTokenFile bool
	}{
		{"a client without a token", helloWithToken(nil), true},
		{"a client with another instance's token", helloWithToken(protocol.Ptr(anotherInstancesToken)), false},
		{"the native app with the host token but no client token", nativeApp, false},
	} {
		impostor := w.Connect(c.hello, nil)

		refusal := testworld.Refused(impostor)
		if got := protocol.Deref(refusal.ErrorCode); got != protocol.ErrorCodeUnauthorizedClient {
			t.Errorf("%s: error_code = %q, want %q", c.name, got, protocol.ErrorCodeUnauthorizedClient)
		}
		if message := protocol.Deref(refusal.Error); c.namesTokenFile && !strings.Contains(message, config.ClientTokenPath()) {
			t.Errorf("%s: refusal %q does not name the token file %s", c.name, message, config.ClientTokenPath())
		}
		expectRefusalClose(t, impostor)
	}
}

func helloWithToken(token *string) protocol.ClientHelloMessage {
	return protocol.ClientHelloMessage{
		Cmd:          protocol.CmdClientHello,
		ClientKind:   "remote-web",
		Version:      "protocol-" + protocol.ProtocolVersion,
		Capabilities: []string{},
		ClientToken:  token,
	}
}

func expectRefusalClose(t *testing.T, p *testworld.Peer) {
	t.Helper()
	status := p.Closed()
	if status.Code != websocket.StatusPolicyViolation || status.Reason != protocol.ErrorCodeUnauthorizedClient {
		t.Fatalf("closed with %d %q, want %d %q", status.Code, status.Reason, websocket.StatusPolicyViolation, protocol.ErrorCodeUnauthorizedClient)
	}
	var seen []string
	for _, e := range p.Received() {
		seen = append(seen, e.Event)
	}
	if !slices.Equal(seen, []string{protocol.EventCommandError}) {
		t.Fatalf("a refused client received %v before the close, want only its refusal", seen)
	}
}

func TestOnlyAnAppHelloWithTheHostTokenAndNoWebOriginIsTrusted(t *testing.T) {
	w := newFsWorld(t)
	external := fsDir(t, "external")
	webPage := http.Header{"Origin": {"http://localhost:5173"}}
	for _, c := range []struct {
		name      string
		kind      string
		hostToken *string
		header    http.Header
		trusted   bool
	}{
		{"the native app with the host token", protocol.ClientKindNativeApp, protocol.Ptr(config.BrowserHostToken()), nil, true},
		{"the native app without the host token", protocol.ClientKindNativeApp, nil, nil, false},
		{"the native app with a wrong host token", protocol.ClientKindNativeApp, protocol.Ptr("not-the-host-token"), nil, false},
		{"a web page claiming to be the native app", protocol.ClientKindNativeApp, protocol.Ptr(config.BrowserHostToken()), webPage, false},
		{"another client kind with the host token", "harness-observer", protocol.Ptr(config.BrowserHostToken()), nil, false},
	} {
		hello := helloWithToken(protocol.Ptr(config.ClientToken()))
		hello.ClientKind = c.kind
		hello.BrowserHostToken = c.hostToken
		p := w.Connect(hello, c.header)
		testworld.Await[protocol.InitialStateMessage](p, protocol.EventInitialState, nil)

		listed := fsAskList(p, external, "")
		if listed.Success != c.trusted {
			t.Errorf("%s: listing an explicit root succeeded=%v (%s), want trusted=%v", c.name, listed.Success, protocol.Deref(listed.Error), c.trusted)
		}
	}
}

func TestOnlyATrustedAppMaySendFramesPastTheSocketFrameLimit(t *testing.T) {
	w := newFsWorld(t)
	oversized := map[string]any{
		"cmd": protocol.CmdGetSettings,
		"pad": strings.Repeat("x", protocol.MaxSocketFrameBytes+1<<20),
	}
	hello := helloWithToken(protocol.Ptr(config.ClientToken()))
	hello.ClientKind = protocol.ClientKindNativeApp

	untrusted := w.Connect(hello, nil)
	testworld.Await[protocol.InitialStateMessage](untrusted, protocol.EventInitialState, nil)
	untrusted.Send(oversized)
	if status := untrusted.Closed(); status.Code != websocket.StatusMessageTooBig {
		t.Fatalf("an untrusted client's oversized frame closed it with %d %q, want %d", status.Code, status.Reason, websocket.StatusMessageTooBig)
	}

	hello.BrowserHostToken = protocol.Ptr(config.BrowserHostToken())
	native := w.Connect(hello, nil)
	testworld.Await[protocol.InitialStateMessage](native, protocol.EventInitialState, nil)
	testworld.Request(native, oversized, protocol.EventSettingsUpdated,
		func(protocol.WebSocketEvent) bool { return true })
}
