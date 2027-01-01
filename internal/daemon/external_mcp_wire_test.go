package daemon_test

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"

	"github.com/google/uuid"
	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/script"
	"github.com/victorarias/attn/internal/testworld"
)

func requestClientPairing(t *testing.T, w *world, name string, kind protocol.ClientKind) (protocol.SenderPairingRequest, <-chan pairOutcome) {
	t.Helper()
	printed := make(chan protocol.SenderPairingRequest, 1)
	outcome := make(chan pairOutcome, 1)
	go func() {
		conn, err := w.DialUnix()
		if err != nil {
			outcome <- pairOutcome{err: err}
			return
		}
		defer conn.Close()
		frame, err := json.Marshal(protocol.SenderPairMessage{
			Cmd:  protocol.CmdSenderPair,
			Name: name,
			Kind: protocol.Ptr(kind),
		})
		if err != nil {
			outcome <- pairOutcome{err: err}
			return
		}
		if _, err := conn.Write(append(frame, '\n')); err != nil {
			outcome <- pairOutcome{err: err}
			return
		}
		dec := json.NewDecoder(conn)
		var first protocol.Response
		if err := dec.Decode(&first); err != nil {
			outcome <- pairOutcome{err: err}
			return
		}
		if !first.Ok || first.SenderPairing == nil {
			outcome <- pairOutcome{err: fmt.Errorf("pair start: %s", protocol.Deref(first.Error))}
			return
		}
		printed <- *first.SenderPairing
		var second protocol.Response
		if err := dec.Decode(&second); err != nil {
			outcome <- pairOutcome{err: err}
			return
		}
		if !second.Ok || second.PairedSenderToken == nil {
			outcome <- pairOutcome{err: fmt.Errorf("pair finish: %s", protocol.Deref(second.Error))}
			return
		}
		outcome <- pairOutcome{token: second.PairedSenderToken}
	}()
	select {
	case r := <-printed:
		return r, outcome
	case o := <-outcome:
		t.Fatalf("pairing %s (%s) ended before asking the user: %v", name, kind, o.err)
	}
	return protocol.SenderPairingRequest{}, nil
}

func decideClientPairing(t *testing.T, app *testworld.Peer, pairingID string, allow bool, expectedProfileID *protocol.ProfileID) protocol.SenderPairDecideResultMessage {
	t.Helper()
	id := uuid.NewString()
	return testworld.Request(app, protocol.SenderPairDecideMessage{
		Cmd:               protocol.CmdSenderPairDecide,
		RequestID:         id,
		PairingID:         pairingID,
		Allow:             allow,
		ExpectedProfileID: expectedProfileID,
	}, protocol.EventSenderPairDecideResult, func(r protocol.SenderPairDecideResultMessage) bool { return r.RequestID == id })
}

func pairMCPClientInApp(t *testing.T, w *world, app *testworld.Peer, profileID, name string) *protocol.PairedSenderToken {
	t.Helper()
	req, outcome := requestClientPairing(t, w, name, protocol.ClientKindMcp)
	if protocol.Deref(req.Kind) != protocol.ClientKindMcp {
		t.Fatalf("pairing request kind = %v, want %q", req.Kind, protocol.ClientKindMcp)
	}
	res := decideClientPairing(t, app, req.ID, true, protocol.Ptr(protocol.ProfileID(profileID)))
	if !res.Success {
		t.Fatalf("allowing MCP client %s: %+v", name, res)
	}
	paired := <-outcome
	if paired.err != nil {
		t.Fatalf("pairing MCP client %s: %v", name, paired.err)
	}
	return paired.token
}

func listClients(t *testing.T, w *world, profile string, kind *protocol.ClientKind) []protocol.PairedSender {
	t.Helper()
	conn, err := w.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	msg := protocol.SenderListMessage{Cmd: protocol.CmdSenderList, Kind: kind}
	if profile != "" {
		msg.ProfileID = protocol.Ptr(protocol.ProfileRef(profile))
	}
	frame, err := json.Marshal(msg)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := conn.Write(append(frame, '\n')); err != nil {
		t.Fatal(err)
	}
	var resp protocol.Response
	if err := json.NewDecoder(conn).Decode(&resp); err != nil {
		t.Fatal(err)
	}
	if !resp.Ok {
		t.Fatalf("sender_list failed: %s", protocol.Deref(resp.Error))
	}
	return resp.PairedSenders
}

func revokeClients(t *testing.T, w *world, profile, target string, kind *protocol.ClientKind, all bool) error {
	t.Helper()
	conn, err := w.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	msg := protocol.SenderUnpairMessage{Cmd: protocol.CmdSenderUnpair, Sender: target, Kind: kind}
	if profile != "" {
		msg.ProfileID = protocol.Ptr(protocol.ProfileRef(profile))
	}
	if all {
		msg.All = protocol.Ptr(true)
	}
	frame, err := json.Marshal(msg)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := conn.Write(append(frame, '\n')); err != nil {
		t.Fatal(err)
	}
	var resp protocol.Response
	if err := json.NewDecoder(conn).Decode(&resp); err != nil {
		t.Fatal(err)
	}
	if !resp.Ok {
		return fmt.Errorf("%s", protocol.Deref(resp.Error))
	}
	return nil
}

type gatedBody struct {
	payload []byte
	started chan struct{}
	release chan struct{}
	once    sync.Once
	offset  int
}

func (g *gatedBody) Read(p []byte) (int, error) {
	g.once.Do(func() { close(g.started) })
	<-g.release
	if g.offset >= len(g.payload) {
		return 0, io.EOF
	}
	n := copy(p, g.payload[g.offset:])
	g.offset += n
	return n, nil
}

func unpairClientsWS(t *testing.T, peer *testworld.Peer, msg protocol.SenderUnpairMessage) protocol.SenderUnpairResultMessage {
	t.Helper()
	id := uuid.NewString()
	msg.Cmd = protocol.CmdSenderUnpair
	msg.RequestID = protocol.Ptr(id)
	return testworld.Request(peer, msg, protocol.EventSenderUnpairResult, func(r protocol.SenderUnpairResultMessage) bool {
		return r.RequestID == id
	})
}

func externalCaller(w *world, bearer string) agentToolsCaller {
	return agentToolsCaller{
		w:        w,
		bearer:   bearer,
		endpoint: "http://" + w.WSAddr + "/v1/mcp",
	}
}

func postExternalMCP(t *testing.T, w *world, host, origin, bearer string, body []byte) (int, http.Header, string) {
	t.Helper()
	req, err := http.NewRequest(http.MethodPost, "http://"+w.WSAddr+"/v1/mcp", bytes.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	if host != "" {
		req.Host = host
	}
	req.Header.Set("Content-Type", "application/json")
	if origin != "" {
		req.Header.Set("Origin", origin)
	}
	if bearer != "" {
		req.Header.Set("Authorization", "Bearer "+bearer)
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	out, _ := io.ReadAll(resp.Body)
	return resp.StatusCode, resp.Header, string(out)
}

type catalogEntry struct {
	Command   string         `json:"command"`
	Name      string         `json:"name"`
	Effect    string         `json:"effect"`
	External  bool           `json:"external"`
	Signature string         `json:"signature"`
	Args      map[string]any `json:"args"`
}

type sharedToolName struct{ hidden, external catalogEntry }

func externalCatalog(t *testing.T) (ext, nonExt []catalogEntry, shared []sharedToolName) {
	t.Helper()
	raw, err := os.ReadFile("agent_tools_generated.json")
	if err != nil {
		t.Fatal(err)
	}
	var parsed struct {
		Tools []catalogEntry `json:"tools"`
	}
	if err := json.Unmarshal(raw, &parsed); err != nil {
		t.Fatal(err)
	}
	external := map[string]catalogEntry{}
	for _, entry := range parsed.Tools {
		if entry.External {
			ext = append(ext, entry)
			external[entry.Name] = entry
		}
	}
	for _, entry := range parsed.Tools {
		if entry.External {
			continue
		}
		if namesake, taken := external[entry.Name]; taken {
			shared = append(shared, sharedToolName{hidden: entry, external: namesake})
		} else {
			nonExt = append(nonExt, entry)
		}
	}
	return ext, nonExt, shared
}

func TestExternalMCPHTTPAndTokenBoundaries(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.TrustedApp(), w.Client()
	home := app.SelectedProfile()
	registerSessions(t, w, cli, "target")

	initReq := []byte(`{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}`)

	if status, _, _ := postExternalMCP(t, w, "", "", "any", initReq); status != http.StatusNotFound {
		t.Fatalf("/v1/mcp with external_mcp_enabled=false answered %d, want 404", status)
	}
	shownOff := testworld.Request(app, protocol.SendersGetMessage{Cmd: protocol.CmdSendersGet}, protocol.EventSendersUpdated, func(protocol.SendersUpdatedMessage) bool { return true })
	if shownOff.McpURL != nil {
		t.Fatalf("mcp_url with external_mcp_enabled=false = %v, want nil", *shownOff.McpURL)
	}

	setSetting(t, app, "external_mcp_enabled", "true")
	shownOn := testworld.Await(app, protocol.EventSendersUpdated, func(m protocol.SendersUpdatedMessage) bool { return m.McpURL != nil })
	wantURL := "http://" + w.WSAddr + "/v1/mcp"
	if protocol.Deref(shownOn.McpURL) != wantURL {
		t.Fatalf("mcp_url = %q, want %q", protocol.Deref(shownOn.McpURL), wantURL)
	}

	mcpClient := pairMCPClientInApp(t, w, app, home, "Claude Desktop")
	senderClient := pairSenderInApp(t, cli, app, "Capture Helper")

	if status, _, _ := postExternalMCP(t, w, "", "https://evil.example", mcpClient.Token, initReq); status != http.StatusForbidden {
		t.Fatalf("/v1/mcp with Origin answered %d, want 403", status)
	}
	if status, _, _ := postExternalMCP(t, w, "", "https://evil.example", "", initReq); status != http.StatusForbidden {
		t.Fatalf("/v1/mcp with Origin and no token answered %d, want 403", status)
	}
	if status, _, _ := postExternalMCP(t, w, "evil.example", "", mcpClient.Token, initReq); status != http.StatusForbidden {
		t.Fatalf("/v1/mcp with bad Host answered %d, want 403", status)
	}
	if status, hdr, _ := postExternalMCP(t, w, "", "", senderClient.Token, initReq); status != http.StatusUnauthorized || hdr.Get("WWW-Authenticate") != "Bearer" {
		t.Fatalf("sender token on /v1/mcp answered %d with WWW-Authenticate=%q, want 401 Bearer", status, hdr.Get("WWW-Authenticate"))
	}
	oversized := bytes.Repeat([]byte("a"), (1<<20)+64)
	if status, _, _ := postExternalMCP(t, w, "", "", mcpClient.Token, oversized); status != http.StatusRequestEntityTooLarge {
		t.Fatalf("oversized body on /v1/mcp answered %d, want 413", status)
	}

	for _, msg := range authoringAs(&mcpClient.Token, home) {
		if err := author(cli, msg); err == nil {
			t.Fatalf("mcp token authorized %T on command socket", msg)
		}
	}
	if err := author(cli, protocol.SenderSessionsMessage{Cmd: protocol.CmdSenderSessions, SenderToken: mcpClient.Token}); err == nil {
		t.Fatal("mcp token authorized sender_sessions")
	}

	files, err := filepath.Glob(filepath.Join(w.Dir, "*.db*"))
	if err != nil || len(files) == 0 {
		t.Fatalf("database files in %s: %v %v", w.Dir, files, err)
	}
	for _, file := range files {
		data, err := os.ReadFile(file)
		if err != nil {
			t.Fatal(err)
		}
		if bytes.Contains(data, []byte(mcpClient.Token)) {
			t.Fatalf("%s holds raw MCP client token", file)
		}
	}

	ext := externalCaller(w, mcpClient.Token)
	session, err := ext.connect(t)
	if err != nil {
		t.Fatalf("connecting to /v1/mcp: %v", err)
	}
	listed, err := session.ListTools(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	wantTools := map[string]bool{"attn_read": true, "attn_do": false, "skill": true}
	if len(listed.Tools) != len(wantTools) {
		t.Fatalf("got %d tools on /v1/mcp, want %d", len(listed.Tools), len(wantTools))
	}
	for _, tool := range listed.Tools {
		wantRO, ok := wantTools[tool.Name]
		if !ok {
			t.Fatalf("unexpected tool %q on /v1/mcp", tool.Name)
		}
		if tool.Annotations == nil || tool.Annotations.ReadOnlyHint != wantRO {
			t.Fatalf("tool %s annotations = %+v, want ReadOnlyHint=%t", tool.Name, tool.Annotations, wantRO)
		}
		if tool.Meta["anthropic/maxResultSizeChars"] != float64(script.ResultText) {
			t.Fatalf("tool %s maxResultSizeChars = %v, want %d", tool.Name, tool.Meta["anthropic/maxResultSizeChars"], script.ResultText)
		}
	}

	for _, call := range []string{`seed_note({seed: "s-zzzzzz", text: "nope"})`, `seed_plant({title: "nope"})`, `seed_harvest({seed: "s-zzzzzz", reason: "nope"})`, `agent_msg({target: "target", text: "nope"})`} {
		text, failed := ext.script(t, "attn_read", call)
		if !failed || !strings.Contains(text, "acts") {
			t.Fatalf("attn_read running %s answered failed=%t text=%q, want acts refusal", call, failed, text)
		}
	}

	// Slow-body request pre-authenticated before token revocation is refused before dispatch.
	slowClient := pairMCPClientInApp(t, w, app, home, "Slow Revoke Client")
	slowBody := &gatedBody{payload: initReq, started: make(chan struct{}), release: make(chan struct{})}
	slowReq, err := http.NewRequest(http.MethodPost, "http://"+w.WSAddr+"/v1/mcp", slowBody)
	if err != nil {
		t.Fatal(err)
	}
	slowReq.Header.Set("Content-Type", "application/json")
	slowReq.Header.Set("Authorization", "Bearer "+slowClient.Token)
	type slowReply struct {
		status int
		auth   string
		err    error
	}
	slowDone := make(chan slowReply, 1)
	go func() {
		resp, err := http.DefaultClient.Do(slowReq)
		if err != nil {
			slowDone <- slowReply{err: err}
			return
		}
		_, _ = io.Copy(io.Discard, resp.Body)
		_ = resp.Body.Close()
		slowDone <- slowReply{status: resp.StatusCode, auth: resp.Header.Get("WWW-Authenticate")}
	}()
	<-slowBody.started
	if err := revokeClients(t, w, home, slowClient.Sender.ID, protocol.Ptr(protocol.ClientKindMcp), false); err != nil {
		t.Fatal(err)
	}
	close(slowBody.release)
	if got := <-slowDone; got.err != nil || got.status != http.StatusUnauthorized || got.auth != "Bearer" {
		t.Fatalf("slow-body revoked request = %+v, want 401 Bearer", got)
	}

	if err := revokeClients(t, w, home, mcpClient.Sender.ID, protocol.Ptr(protocol.ClientKindMcp), false); err != nil {
		t.Fatal(err)
	}
	if status, hdr, _ := postExternalMCP(t, w, "", "", mcpClient.Token, initReq); status != http.StatusUnauthorized || hdr.Get("WWW-Authenticate") != "Bearer" {
		t.Fatalf("revoked token answered %d with WWW-Authenticate=%q, want 401 Bearer", status, hdr.Get("WWW-Authenticate"))
	}

	// Slow-body request pre-authenticated before disabling external_mcp_enabled is refused with 404.
	disableClient := pairMCPClientInApp(t, w, app, home, "Slow Disable Client")
	disableBody := &gatedBody{payload: initReq, started: make(chan struct{}), release: make(chan struct{})}
	disableReq, err := http.NewRequest(http.MethodPost, "http://"+w.WSAddr+"/v1/mcp", disableBody)
	if err != nil {
		t.Fatal(err)
	}
	disableReq.Header.Set("Content-Type", "application/json")
	disableReq.Header.Set("Authorization", "Bearer "+disableClient.Token)
	disableDone := make(chan slowReply, 1)
	go func() {
		resp, err := http.DefaultClient.Do(disableReq)
		if err != nil {
			disableDone <- slowReply{err: err}
			return
		}
		_, _ = io.Copy(io.Discard, resp.Body)
		_ = resp.Body.Close()
		disableDone <- slowReply{status: resp.StatusCode}
	}()
	<-disableBody.started
	setSetting(t, app, "external_mcp_enabled", "false")
	shownOffAgain := testworld.Await(app, protocol.EventSendersUpdated, func(m protocol.SendersUpdatedMessage) bool { return m.McpURL == nil })
	if shownOffAgain.McpURL != nil {
		t.Fatalf("mcp_url after disabling = %v, want nil", *shownOffAgain.McpURL)
	}
	close(disableBody.release)
	if got := <-disableDone; got.err != nil || got.status != http.StatusNotFound {
		t.Fatalf("slow-body disabled request = %+v, want 404", got)
	}
	if status, _, _ := postExternalMCP(t, w, "", "", disableClient.Token, initReq); status != http.StatusNotFound {
		t.Fatalf("/v1/mcp after disabling answered %d, want 404", status)
	}
}

func TestExternalMCPTwoProfileIsolationAndCatalogSweep(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	endEachWindow(w, machinevitals.WindowTimer)
	app, cli := w.TrustedApp(), w.Client()
	setSetting(t, app, "external_mcp_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	setSetting(t, app, "conversation_search_enabled", "true")
	home := app.SelectedProfile()
	private := createProfile(app, "Private")

	homeDir := w.Path("home-repo")
	privateDir := w.Path("private-repo")
	if err := os.MkdirAll(homeDir, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(privateDir, 0o700); err != nil {
		t.Fatal(err)
	}

	homeSession := w.Spawn(app, fakeagent.Claude, homeDir, func(m *protocol.SpawnSessionMessage) {
		m.Label = protocol.Ptr("HOME_SENTINEL_SESSION")
		m.ProfileID = protocol.ProfileID(home)
	})
	sayIn := func(session, words string) {
		t.Helper()
		run := w.Launched(session)
		app.TypeLine(session, words)
		run.Prompted()
		run.Reply("Heard. <!-- attn:state=idle -->")
	}
	sayIn(homeSession, "HOME_SENTINEL_WORDS")
	selectProfile(app, string(private.ID))
	privateSession := w.Spawn(app, fakeagent.Claude, privateDir, func(m *protocol.SpawnSessionMessage) {
		m.Label = protocol.Ptr("PRIVATE_SENTINEL_SESSION")
		m.ProfileID = private.ID
	})
	sayIn(privateSession, "PRIVATE_SENTINEL_WORDS")
	privatePeer := w.Spawn(app, fakeagent.Claude, privateDir, func(m *protocol.SpawnSessionMessage) {
		m.Label = protocol.Ptr("PRIVATE_SENTINEL_PEER")
		m.ProfileID = private.ID
	})
	w.Launched(privatePeer)
	var privateAuto protocol.AutomationDefinitionSummary
	if err := cli.RunCommand("automation apply", protocol.SessionID(privateSession), map[string]any{
		"definition": fmt.Sprintf("api_version: attn.dev/automations/v1alpha1\nname: PRIVATE_SENTINEL_AUTO\ntrigger: {type: manual}\nprompt: PRIVATE_SENTINEL_PROMPT\nlaunch: {driver: claude}\nlocation: {type: directory, path: %q}\n", privateDir),
	}, &privateAuto); err != nil {
		t.Fatal(err)
	}
	selectProfile(app, home)

	var privateMsg protocol.AgentMsgResult
	if err := cli.RunCommand("agent msg", protocol.SessionID(privatePeer), map[string]any{"target": privateSession, "text": "PRIVATE_SENTINEL_PEER_MSG"}, &privateMsg); err != nil {
		t.Fatal(err)
	}

	homeSeed, err := cli.SeedPlant(protocol.SessionID(homeSession), "HOME_SENTINEL_SEED", "HOME_SENTINEL_BODY", "", "")
	if err != nil {
		t.Fatal(err)
	}
	privateSeed, err := cli.SeedPlant(protocol.SessionID(privateSession), "PRIVATE_SENTINEL_SEED", "PRIVATE_SENTINEL_BODY", "", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := cli.SeedNote(protocol.SessionID(homeSession), homeSeed.ID, "HOME_SENTINEL_NOTE", "", false, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := cli.SeedNote(protocol.SessionID(privateSession), privateSeed.ID, "PRIVATE_SENTINEL_NOTE", "", false, nil); err != nil {
		t.Fatal(err)
	}
	var homeBed protocol.SeedBedResult
	if err := cli.RunCommand("seed bed add", protocol.SessionID(homeSession), map[string]any{"name": "HOME_SENTINEL_BED"}, &homeBed); err != nil {
		t.Fatal(err)
	}
	var privateBed protocol.SeedBedResult
	if err := cli.RunCommand("seed bed add", protocol.SessionID(privateSession), map[string]any{"name": "PRIVATE_SENTINEL_BED"}, &privateBed); err != nil {
		t.Fatal(err)
	}
	var homeCrew protocol.CrewMember
	if err := cli.RunCommand("crew create", protocol.SessionID(homeSession), map[string]any{"name": "home-crew", "agent": "claude"}, &homeCrew); err != nil {
		t.Fatal(err)
	}
	var privateCrew protocol.CrewMember
	if err := cli.RunCommand("crew create", protocol.SessionID(privateSession), map[string]any{"name": "private-crew", "agent": "claude"}, &privateCrew); err != nil {
		t.Fatal(err)
	}
	homeAsk, err := cli.AskOpen(protocol.SessionID(homeSession), "", "HOME_SENTINEL_ASK\n\n:::question\nProceed?\n- [ ] Yes\n- [ ] No\n:::\n", "", homeDir)
	if err != nil {
		t.Fatal(err)
	}
	privateAsk, err := cli.AskOpen(protocol.SessionID(privateSession), "", "PRIVATE_SENTINEL_ASK\n\n:::question\nSecret?\n- [ ] Yes\n- [ ] No\n:::\n", "", privateDir)
	if err != nil {
		t.Fatal(err)
	}

	failing := brief(privateDir, "PRIVATE_SENTINEL_BRIEF")
	failing.RequestID = uuid.NewString()
	failing.Agent = protocol.Ptr("missing-agent")
	inPrivate := cli.WithGardenProfile(string(private.ID), protocol.SessionID(privateSession))
	if _, err := inPrivate.Delegate(failing); err == nil {
		t.Fatal("delegating to an agent that does not exist worked")
	}
	privateDelegation, err := inPrivate.DelegationStatus(failing.RequestID)
	if err != nil {
		t.Fatal(err)
	}

	homeClient := pairMCPClientInApp(t, w, app, home, "Home MCP")
	ext := externalCaller(w, homeClient.Token)
	extTools, nonExtTools, sharedNames := externalCatalog(t)

	t.Run("default deny for every non-external command", func(t *testing.T) {
		session, err := ext.connect(t)
		if err != nil {
			t.Fatalf("connect /v1/mcp: %v", err)
		}
		callSkill := func(args map[string]any) *mcp.CallToolResult {
			res, err := session.CallTool(context.Background(), &mcp.CallToolParams{Name: "skill", Arguments: args})
			if err != nil {
				t.Fatalf("skill(%v): %v", args, err)
			}
			return res
		}
		skillMap := resultText(callSkill(map[string]any{}))
		var callChecks strings.Builder
		callChecks.WriteString("const leaked = [];\n")
		for _, entry := range nonExtTools {
			fmt.Fprintf(&callChecks, "try { %s({}); leaked.push(%q); } catch (e) { if (!(e instanceof ReferenceError)) leaked.push(%q + ':' + e); }\n", entry.Name, entry.Name, entry.Name)
		}
		callChecks.WriteString("return leaked;")
		for _, tool := range []string{"attn_read", "attn_do"} {
			text, failed := ext.script(t, tool, callChecks.String())
			if failed {
				t.Fatalf("%s non-external sweep failed: %s", tool, text)
			}
			said, _ := scriptAnswer(t, text)
			var leaked []string
			if err := json.Unmarshal([]byte(said), &leaked); err != nil {
				t.Fatalf("decode %s non-external sweep: %v (%s)", tool, err, said)
			}
			if len(leaked) > 0 {
				t.Errorf("%s exposed non-external commands: %v", tool, leaked)
			}
		}

		var searchChecks strings.Builder
		searchChecks.WriteString("const leaked = [];\n")
		for _, entry := range nonExtTools {
			fmt.Fprintf(&searchChecks, "for (const item of search({query: %q, limit: 20}).items) { if (item.name === %q) leaked.push(%q); }\n", entry.Name, entry.Name, entry.Name)
		}
		searchChecks.WriteString("return leaked;")
		searchText, searchFailed := ext.script(t, "attn_read", searchChecks.String())
		if searchFailed {
			t.Fatalf("non-external search sweep failed: %s", searchText)
		}
		said, _ := scriptAnswer(t, searchText)
		var searchLeaked []string
		if err := json.Unmarshal([]byte(said), &searchLeaked); err != nil {
			t.Fatalf("decode search sweep: %v (%s)", err, said)
		}
		if len(searchLeaked) > 0 {
			t.Errorf("search() leaked non-external commands: %v", searchLeaked)
		}

		for _, entry := range nonExtTools {
			res := callSkill(map[string]any{"command": entry.Name})
			resText := resultText(res)
			hasExternalSubcommand := false
			for _, extEntry := range extTools {
				if strings.HasPrefix(extEntry.Name, entry.Name+"_") {
					hasExternalSubcommand = true
					break
				}
			}
			if hasExternalSubcommand {
				if strings.Contains(resText, entry.Name+"(") {
					t.Errorf("skill({command: %q}) leaked non-external command itself: %s", entry.Name, resText)
				}
			} else if !res.IsError || !strings.HasPrefix(resText, "no_such_command:") {
				t.Errorf("skill({command: %q}) answered %q, want no_such_command", entry.Name, resText)
			}
			if strings.Contains(skillMap, "- "+entry.Name+"(") {
				t.Errorf("skill() map listed non-external command %s", entry.Name)
			}
		}

		for _, c := range sharedNames {
			taught := resultText(callSkill(map[string]any{"command": c.external.Name}))
			if !strings.Contains(taught, c.external.Signature) || strings.Contains(taught, c.hidden.Signature) {
				t.Errorf("skill({command: %q}) answered %q, want the external %s and not %s", c.external.Name, taught, c.external.Signature, c.hidden.Signature)
			}
			found, failed := ext.script(t, "attn_read", fmt.Sprintf("return search({query: %q, limit: 20}).items.filter(item => item.name === %q).map(item => item.signature)", c.external.Name, c.external.Name))
			said, _ := scriptAnswer(t, found)
			var signatures []string
			if failed || json.Unmarshal([]byte(said), &signatures) != nil || !slices.Equal(signatures, []string{c.external.Signature}) {
				t.Errorf("search() for %s found %q, want only %s", c.external.Name, found, c.external.Signature)
			}
			hiddenArgs := map[string]string{}
			for arg := range c.hidden.Args {
				hiddenArgs[strings.TrimSuffix(arg, "?")] = "x"
			}
			args, _ := json.Marshal(hiddenArgs)
			if text, failed := ext.script(t, "attn_do", fmt.Sprintf("return %s(%s)", c.hidden.Name, args)); !failed || !strings.Contains(text, "usage: ") {
				t.Errorf("%s with the arguments of the hidden %q answered failed=%t %q, want its arguments refused", c.hidden.Name, c.hidden.Command, failed, text)
			}
		}
	})

	t.Run("completeness-gated two-profile isolation sweep", func(t *testing.T) {
		type probe struct {
			expr        string
			mustFail    bool
			mustContain string
			forbid      string
		}
		probes := map[string]probe{
			"activity":           {expr: `activity({})`},
			"activity clear":     {expr: fmt.Sprintf(`activity_clear({id: %q})`, privateSession), mustFail: true},
			"agent list":         {expr: `agent_list({})`},
			"agent peek":         {expr: fmt.Sprintf(`agent_peek({target: %q})`, privateSession), mustFail: true},
			"agent msg":          {expr: fmt.Sprintf(`agent_msg({target: %q, text: "cross"})`, privateSession), mustFail: true},
			"agent msg-status":   {expr: fmt.Sprintf(`agent_msg_status({message: %q})`, privateMsg.MessageID), mustFail: true},
			"ask list":           {expr: `ask_list({})`},
			"ask show":           {expr: fmt.Sprintf(`ask_show({ask: %q})`, privateAsk.ID), mustFail: true},
			"ask answer":         {expr: fmt.Sprintf(`ask_answer({ask: %q, note: "cross"})`, privateAsk.ID), mustFail: true},
			"ask close":          {expr: fmt.Sprintf(`ask_close({ask: %q, reason: "cross"})`, privateAsk.ID), mustFail: true},
			"automation list":    {expr: `automation_list({})`},
			"automation show":    {expr: fmt.Sprintf(`automation_show({id: %d})`, privateAuto.ID), mustFail: true},
			"automation runs":    {expr: fmt.Sprintf(`automation_runs({id: %d})`, privateAuto.ID), mustContain: `"runs":[]`},
			"crew list":          {expr: `crew_list({})`, forbid: "private-crew"},
			"crew start":         {expr: `crew_start({member: "private-crew"})`, mustFail: true},
			"crew close":         {expr: `crew_close({member: "private-crew"})`, mustFail: true},
			"delegate":           {expr: fmt.Sprintf(`delegate({seed: %q, cwd: %q, model: "opus"})`, privateSeed.ID, homeDir), mustFail: true},
			"delegate status":    {expr: fmt.Sprintf(`delegate_status({id: %q})`, privateDelegation.OperationID), mustFail: true},
			"guide":              {expr: `guide({})`},
			"machine ls":         {expr: `machine_ls({})`},
			"seed search":        {expr: `seed_search({query: "PRIVATE_SENTINEL"})`},
			"seed plant":         {expr: fmt.Sprintf(`seed_plant({title: "isolated-plant", part_of: %q})`, privateSeed.ID), mustFail: true},
			"seed plot":          {expr: fmt.Sprintf(`seed_plot({plot: {title: "isolated-plot", part_of: %q, children: []}})`, privateSeed.ID), mustFail: true},
			"seed link":          {expr: fmt.Sprintf(`seed_link({a: %q, relation: "related", b: %q})`, homeSeed.ID, privateSeed.ID), mustFail: true},
			"seed unlink":        {expr: fmt.Sprintf(`seed_unlink({a: %q, relation: "related", b: %q})`, homeSeed.ID, privateSeed.ID), mustFail: true},
			"seed ls":            {expr: `seed_ls({})`},
			"seed show":          {expr: fmt.Sprintf(`seed_show({seed: %q})`, privateSeed.ID), mustFail: true},
			"seed notes":         {expr: fmt.Sprintf(`seed_notes({seed: %q})`, privateSeed.ID), mustFail: true},
			"seed note":          {expr: fmt.Sprintf(`seed_note({seed: %q, text: "cross"})`, privateSeed.ID), mustFail: true},
			"seed park":          {expr: fmt.Sprintf(`seed_park({seed: %q, reason: "cross"})`, privateSeed.ID), mustFail: true},
			"seed replant":       {expr: fmt.Sprintf(`seed_replant({seed: %q, reason: "cross"})`, privateSeed.ID), mustFail: true},
			"seed wither":        {expr: fmt.Sprintf(`seed_wither({seed: %q, reason: "cross"})`, privateSeed.ID), mustFail: true},
			"seed harvest":       {expr: fmt.Sprintf(`seed_harvest({seed: %q, reason: "cross"})`, privateSeed.ID), mustFail: true},
			"seed edit":          {expr: fmt.Sprintf(`seed_edit({seed: %q, old: "PRIVATE", new: "cross"})`, privateSeed.ID), mustFail: true},
			"seed bed ls":        {expr: `seed_bed_ls({})`},
			"seed bed assign":    {expr: fmt.Sprintf(`seed_bed_assign({seed: %q, bed: %q})`, homeSeed.ID, privateBed.Bed.ID), mustFail: true},
			"seed pulse":         {expr: fmt.Sprintf(`seed_pulse({seed: %q, pulse: "cross"})`, privateSeed.ID), mustFail: true},
			"session transcript": {expr: fmt.Sprintf(`session_transcript({id: %q})`, privateSession), mustFail: true},
			"session list":       {expr: `session_list({})`},
			"session search":     {expr: fmt.Sprintf(`[session_search({query: "PRIVATE_SENTINEL_WORDS"}), session_search({query: "PRIVATE_SENTINEL_WORDS", profile: %q})]`, private.ID), mustContain: `"conversations":[]`, forbid: `"matches"`},
			"session show":       {expr: fmt.Sprintf(`session_show({id: %q})`, privateSession), mustFail: true},
			"session wait":       {expr: fmt.Sprintf(`session_wait({targets: [%q], timeout: 1})`, privateSession), mustFail: true},
			"session priority":   {expr: fmt.Sprintf(`session_priority({target: %q, priority: "on"})`, privateSession), mustFail: true},
			"session snooze":     {expr: fmt.Sprintf(`session_snooze({ids: [%q], until: "1h"})`, privateSession), mustContain: `"error":`},
			"session unsnooze":   {expr: fmt.Sprintf(`session_unsnooze({ids: [%q]})`, privateSession), mustContain: `"error":`},
			"session rename":     {expr: fmt.Sprintf(`session_rename({target: %q, name: "hacked"})`, privateSession), mustFail: true},
			"skill":              {expr: `skill({})`},
		}
		w.settle()
		var saidInPrivate protocol.SessionSearchResult
		if err := cli.RunCommand("session search", protocol.SessionID(privateSession), map[string]any{"query": "PRIVATE_SENTINEL_WORDS"}, &saidInPrivate); err != nil {
			t.Fatal(err)
		}
		if saidInPrivate.TotalMessages != 1 {
			t.Fatalf("the private profile finds %d of its own messages, want 1", saidInPrivate.TotalMessages)
		}
		missing := strings.NewReplacer(
			privateSession, uuid.NewString(),
			privateMsg.MessageID, uuid.NewString(),
			privateSeed.ID, "s-zzzzzz",
			privateAsk.ID, "a-zzzzzz",
			privateBed.Bed.ID, "b-zzzzzz",
			privateDelegation.OperationID, "op-"+uuid.NewString(),
			"private-crew", "nobody-crew",
			fmt.Sprintf("{id: %d}", privateAuto.ID), "{id: 987654}",
		)
		reference := regexp.MustCompile(`"?\b((op-)?[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}|[0-9a-f]{8}|[sab]-[0-9a-z]{6}|(private|nobody)-crew|987654|` + strconv.Itoa(int(privateAuto.ID)) + `)\b"?`)
		if len(probes) != len(extTools) {
			t.Fatalf("probe map has %d entries, catalog has %d external commands", len(probes), len(extTools))
		}
		var sweep strings.Builder
		sweep.WriteString("const out = {};\n")
		for _, entry := range extTools {
			p, ok := probes[entry.Command]
			if !ok {
				t.Fatalf("missing isolation probe for external command %q", entry.Command)
			}
			for key, expr := range map[string]string{entry.Command: p.expr, "missing " + entry.Command: missing.Replace(p.expr)} {
				fmt.Fprintf(&sweep, "try { out[%q] = { ok: true, value: %s }; } catch (e) { out[%q] = { ok: false, err: String(e) }; }\n", key, expr, key)
			}
		}
		sweep.WriteString("return out;")
		sweepText, sweepFailed := ext.script(t, "attn_do", sweep.String())
		if sweepFailed {
			t.Fatalf("two-profile isolation sweep script failed: %s", sweepText)
		}
		said, _ := scriptAnswer(t, sweepText)
		var outcomes map[string]struct {
			OK    bool            `json:"ok"`
			Value json.RawMessage `json:"value"`
			Err   string          `json:"err"`
		}
		if err := json.Unmarshal([]byte(said), &outcomes); err != nil {
			t.Fatalf("decode sweep outcomes: %v (%s)", err, said)
		}
		for _, entry := range extTools {
			p := probes[entry.Command]
			res, ok := outcomes[entry.Command]
			if !ok {
				t.Fatalf("missing outcome for %q", entry.Command)
			}
			combined := string(res.Value) + "\n" + res.Err
			if strings.Contains(combined, "PRIVATE_SENTINEL") {
				t.Errorf("command %q leaked PRIVATE_SENTINEL: %s", entry.Command, combined)
			}
			if strings.Contains(combined, string(private.ID)) || strings.Contains(combined, `"Private"`) {
				t.Errorf("command %q named the other profile: %s", entry.Command, combined)
			}
			if absent := outcomes["missing "+entry.Command]; missing.Replace(p.expr) != p.expr {
				got, want := reference.ReplaceAllString(combined, "ID"), reference.ReplaceAllString(string(absent.Value)+"\n"+absent.Err, "ID")
				if got != want {
					t.Errorf("command %q on another profile's thing answered\n%s\nand on one that does not exist\n%s\nwant the same words", entry.Command, combined, string(absent.Value)+"\n"+absent.Err)
				}
			} else if p.mustFail {
				t.Errorf("the probe of %q names nothing of the other profile", entry.Command)
			}
			if p.forbid != "" && strings.Contains(combined, p.forbid) {
				t.Errorf("command %q leaked %q: %s", entry.Command, p.forbid, combined)
			}
			if p.mustFail && res.OK {
				t.Errorf("cross-profile command %q unexpectedly succeeded: %s", entry.Command, string(res.Value))
			}
			if p.mustContain != "" && !strings.Contains(combined, p.mustContain) {
				t.Errorf("cross-profile command %q output = %s, want %q", entry.Command, combined, p.mustContain)
			}
		}

		// Verify Private state was not mutated by any cross-profile probe.
		var checkSeed protocol.SeedShowResult
		if err := cli.RunCommand("seed show", protocol.SessionID(privateSession), map[string]any{"seed": privateSeed.ID}, &checkSeed); err != nil {
			t.Fatal(err)
		}
		if checkSeed.Seed.Body != "PRIVATE_SENTINEL_BODY" || checkSeed.Seed.Status != "planted" {
			t.Fatalf("private seed mutated by cross-profile sweep: %+v", checkSeed.Seed)
		}
		var checkAsk protocol.Ask
		if err := cli.RunCommand("ask show", protocol.SessionID(privateSession), map[string]any{"ask": privateAsk.ID}, &checkAsk); err != nil {
			t.Fatal(err)
		}
		if checkAsk.Reply != nil {
			t.Fatalf("private ask mutated by cross-profile sweep: %+v", checkAsk.Reply)
		}
		var checkSess protocol.SessionShowResult
		if err := cli.RunCommand("session show", protocol.SessionID(privateSession), map[string]any{"id": privateSession}, &checkSess); err != nil {
			t.Fatal(err)
		}
		if checkSess.Entry.Label != "PRIVATE_SENTINEL_SESSION" {
			t.Fatalf("private session renamed by cross-profile sweep: %+v", checkSess.Entry)
		}

		readProbeScript := fmt.Sprintf(`return {
			agent_list: agent_list({}),
			seed_ls: seed_ls({}),
			seed_show: seed_show({seed: %q}),
			seed_notes: seed_notes({seed: %q}),
			seed_search: seed_search({query: "HOME_SENTINEL"}),
			ask_list: ask_list({}),
			ask_show: ask_show({ask: %q}),
			crew_list: crew_list({}),
			session_list: session_list({}),
			session_search: session_search({query: "HOME_SENTINEL_WORDS"}),
			seed_bed_ls: seed_bed_ls({}),
		}`, homeSeed.ID, homeSeed.ID, homeAsk.ID)
		readText, readFailed := ext.script(t, "attn_read", readProbeScript)
		if readFailed {
			t.Fatalf("positive read probes failed: %s", readText)
		}
		for _, want := range []string{
			"HOME_SENTINEL_SESSION",
			"HOME_SENTINEL_SEED",
			"HOME_SENTINEL_BODY",
			"HOME_SENTINEL_NOTE",
			"HOME_SENTINEL_ASK",
			"home-crew",
			"HOME_SENTINEL_BED",
			"HOME_SENTINEL_WORDS",
		} {
			if !strings.Contains(readText, want) {
				t.Errorf("positive read probes missing %q in %s", want, readText)
			}
		}
	})

	t.Run("renaming an older profile to another profile ID cannot redirect client scope", func(t *testing.T) {
		listed := profileRequest(app, protocol.ProfileRenameMessage{
			Cmd:              protocol.CmdProfileRename,
			RequestID:        "rename-home-to-private-id",
			ProfileID:        protocol.ProfileID(home),
			Name:             string(private.ID),
			ExpectedRevision: 1,
		}, "rename-home-to-private-id")
		if !listed.Success {
			t.Fatalf("rename home profile: %+v", listed)
		}
		selectProfile(app, string(private.ID))
		privateClient := pairMCPClientInApp(t, w, app, string(private.ID), "Private MCP")
		selectProfile(app, home)
		privExt := externalCaller(w, privateClient.Token)
		text, failed := privExt.script(t, "attn_read", `return seed_ls({})`)
		if failed || !strings.Contains(text, "PRIVATE_SENTINEL_SEED") || strings.Contains(text, "HOME_SENTINEL_SEED") {
			t.Fatalf("private client seed_ls after name collision = failed=%t text=%q", failed, text)
		}
		restore := profileRequest(app, protocol.ProfileRenameMessage{
			Cmd:              protocol.CmdProfileRename,
			RequestID:        "restore-home-name",
			ProfileID:        protocol.ProfileID(home),
			Name:             "Home",
			ExpectedRevision: listed.Profile.Revision,
		}, "restore-home-name")
		if !restore.Success {
			t.Fatalf("restore home profile name: %+v", restore)
		}
	})

	t.Run("deleted profile archive bypass is disabled for external clients", func(t *testing.T) {
		var archived protocol.SeedTransitionResult
		if err := cli.RunCommand("seed harvest", protocol.SessionID(privateSession), map[string]any{"seed": privateSeed.ID, "reason": "done"}, &archived); err != nil {
			t.Fatal(err)
		}
		if err := cli.RunCommand("seed wither", protocol.SessionID(privateSession), map[string]any{"seed": privateDelegation.SeedID, "reason": "never started"}, &archived); err != nil {
			t.Fatal(err)
		}
		var retired protocol.CrewMember
		if err := cli.RunCommand("crew retire", protocol.SessionID(privateSession), map[string]any{"member": "private-crew"}, &retired); err != nil {
			t.Fatal(err)
		}
		var deletedAuto protocol.AutomationDeleteResult
		if err := cli.RunCommand("automation delete", protocol.SessionID(privateSession), map[string]any{"id": privateAuto.ID}, &deletedAuto); err != nil {
			t.Fatal(err)
		}
		if err := cli.Unregister(protocol.SessionID(privateSession)); err != nil {
			t.Fatal(err)
		}
		if err := cli.Unregister(protocol.SessionID(privatePeer)); err != nil {
			t.Fatal(err)
		}
		selectProfile(app, home)
		deleted := profileRequest(app, protocol.ProfileDeleteMessage{
			Cmd:              protocol.CmdProfileDelete,
			RequestID:        "delete-private-mcp",
			ProfileID:        private.ID,
			ExpectedRevision: private.Revision,
		}, "delete-private-mcp")
		if !deleted.Success {
			t.Fatalf("delete Private: %s (%+v)", protocol.Deref(deleted.Error), deleted)
		}
		text, failed := ext.script(t, "attn_read", fmt.Sprintf(`return seed_show({seed: %q})`, privateSeed.ID))
		if !failed || strings.Contains(text, "PRIVATE_SENTINEL") {
			t.Fatalf("external client read archived seed from deleted profile: failed=%t text=%q", failed, text)
		}
		notesText, notesFailed := ext.script(t, "attn_read", fmt.Sprintf(`return seed_notes({seed: %q})`, privateSeed.ID))
		if !notesFailed || strings.Contains(notesText, "PRIVATE_SENTINEL") {
			t.Fatalf("external client read archived seed notes from deleted profile: failed=%t text=%q", notesFailed, notesText)
		}
	})
}

func TestAttnsRecordsNameTheExternalClientThatActed(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.TrustedApp(), w.Client()
	setSetting(t, app, "external_mcp_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	home := app.SelectedProfile()

	dir := w.Path("shop")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	target := w.Spawn(app, fakeagent.Claude, dir, func(m *protocol.SpawnSessionMessage) { m.Label = protocol.Ptr("Worker") })
	w.Launched(target)
	seed := plantForTools(t, w)

	mcpClient := pairMCPClientInApp(t, w, app, home, "Claude External")
	ext := externalCaller(w, mcpClient.Token)

	noteText, noteFailed := ext.script(t, "attn_do", fmt.Sprintf(`return seed_note({seed: %q, text: "from external client"})`, seed))
	if noteFailed {
		t.Fatalf("seed_note failed: %s", noteText)
	}
	if text, failed := ext.script(t, "attn_do", fmt.Sprintf(`return seed_edit({seed: %q, old: %q, new: "edited from outside", note: "why it changed"})`, seed, "Retry the payment call.")); failed {
		t.Fatalf("seed_edit failed: %s", text)
	}
	edited, err := cli.SeedNotes("", seed, client.SeedNotesQuery{})
	if err != nil {
		t.Fatal(err)
	}
	credited := slices.IndexFunc(edited.Notes, func(note protocol.SeedNote) bool { return strings.Contains(note.Body, "why it changed") })
	if credited < 0 || string(edited.Notes[credited].Author.Ref) != "client:"+mcpClient.Sender.ID {
		t.Fatalf("notes after the client's edit = %+v, want the edit credited to client:%s", edited.Notes, mcpClient.Sender.ID)
	}
	var tended protocol.SeedTransitionResult
	if err := cli.RunCommand("seed tend", protocol.SessionID(target), map[string]any{"seed": seed}, &tended); err != nil {
		t.Fatal(err)
	}
	asked := askFrom(t, cli, protocol.SessionID(target), seed, cacheAsk, "", dir)
	if text, failed := ext.script(t, "attn_do", fmt.Sprintf(`return ask_answer({ask: %q, note: "Use Postgres."})`, asked.ID)); failed {
		t.Fatalf("ask_answer failed: %s", text)
	}
	answered, err := cli.SeedNotes("", seed, client.SeedNotesQuery{Limit: 1})
	if err != nil {
		t.Fatal(err)
	}
	if note := answered.Notes[0]; string(note.Author.Ref) != "client:"+mcpClient.Sender.ID || !strings.Contains(note.Body, "Claude External, the user's agent outside attn, answered the ask") {
		t.Fatalf("the answer's note is %+v, want it credited to the client that gave it", note)
	}
	msgText, msgFailed := ext.script(t, "attn_do", fmt.Sprintf(`return agent_msg({target: %q, text: "hello from external"})`, target))
	if msgFailed {
		t.Fatalf("agent_msg failed: %s", msgText)
	}
	said, _ := scriptAnswer(t, msgText)
	var sent protocol.AgentMsgResult
	if err := json.Unmarshal([]byte(said), &sent); err != nil {
		t.Fatalf("decode agent_msg: %v (%s)", err, said)
	}

	statusText, statusFailed := ext.script(t, "attn_read", fmt.Sprintf(`return agent_msg_status({message: %q})`, sent.MessageID))
	if statusFailed {
		t.Fatalf("agent_msg_status failed: %s", statusText)
	}
	if !strings.Contains(statusText, "client:"+mcpClient.Sender.ID) || !strings.Contains(statusText, "Claude External") {
		t.Fatalf("agent_msg_status = %s, want client ref and display name", statusText)
	}

	var batch protocol.AgentInboxBatchResult
	if err := cli.RunCommand("agent inbox", protocol.SessionID(target), map[string]any{"render": true}, &batch); err != nil {
		t.Fatal(err)
	}
	if text := protocol.Deref(batch.Text); !strings.Contains(text, "from Claude External, the user's agent outside attn: hello from external") || strings.Contains(text, "reply:") {
		t.Fatalf("the agent reads the client's message as\n%s", text)
	}

	// Soft-revoke keeps display name resolution intact for historical notes.
	if err := revokeClients(t, w, home, mcpClient.Sender.ID, protocol.Ptr(protocol.ClientKindMcp), false); err != nil {
		t.Fatal(err)
	}
	notes, err := cli.SeedNotes("", seed, client.SeedNotesQuery{Limit: 1})
	if err != nil {
		t.Fatal(err)
	}
	if len(notes.Notes) == 0 || string(notes.Notes[0].Author.Ref) != "client:"+mcpClient.Sender.ID || notes.Notes[0].Author.Name != "Claude External" {
		t.Fatalf("seed note author after revoke = %+v, want Claude External (client:%s)", notes.Notes, mcpClient.Sender.ID)
	}
}

func TestSessionWaitAndAskAnswer(t *testing.T) {
	w := newWorld(t)
	app, cli := w.TrustedApp(), w.Client()
	setSetting(t, app, "external_mcp_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	other := createProfile(app, "Other")

	dir := w.Path("shop")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	target := "wait-target"
	registerSessions(t, w, cli, target)
	if err := cli.UpdateState(protocol.TerminalID(w.Terminal(target)), string(protocol.SessionStateWorking)); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSession(app, target, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	otherTarget := "wait-other"
	if err := w.InjectSession(otherTarget, "OtherWaiter", dir, "claude", string(other.ID)); err != nil {
		t.Fatal(err)
	}
	otherAsk, err := cli.AskOpen(protocol.SessionID(otherTarget), "", "Other?\n\n:::question\nSecret?\n- [ ] Yes\n- [ ] No\n:::\n", "", dir)
	if err != nil {
		t.Fatal(err)
	}

	mcpClient := pairMCPClientInApp(t, w, app, app.SelectedProfile(), "Wait Client")
	ext := externalCaller(w, mcpClient.Token)
	callScript := func(tool, source string) (string, bool) {
		return ext.script(t, tool, source)
	}

	// Invalid timeouts and cross-profile target.
	for _, bad := range []int{0, -1, 21} {
		text, failed := callScript("attn_read", fmt.Sprintf(`return session_wait({targets: [%q], timeout: %d})`, target, bad))
		if !failed || !strings.Contains(text, "usage") {
			t.Fatalf("timeout %d gave failed=%t text=%q, want usage", bad, failed, text)
		}
	}
	if text, failed := callScript("attn_read", fmt.Sprintf(`return session_wait({targets: [%q], timeout: 1})`, otherTarget)); !failed || !strings.Contains(text, "session_not_found") {
		t.Fatalf("cross-profile session_wait gave failed=%t text=%q, want session_not_found", failed, text)
	}

	// Timeout under fake stepclock.
	type res struct {
		text   string
		failed bool
	}
	ch := make(chan res, 1)
	armings := w.clock.Armings()
	go func() {
		text, failed := callScript("attn_read", fmt.Sprintf(`return session_wait({targets: [%q], timeout: 5})`, target))
		ch <- res{text, failed}
	}()
	if !w.clock.AwaitArmedSince(t.Context(), "session-wait", armings) {
		t.Fatal("session-wait timer was never armed")
	}
	w.clock.Fire("session-wait")
	got := <-ch
	said, _ := scriptAnswer(t, got.text)
	var waitRes protocol.SessionWaitResult
	if got.failed || json.Unmarshal([]byte(said), &waitRes) != nil || !waitRes.TimedOut {
		t.Fatalf("session_wait timeout = %+v (failed=%t text=%q), want TimedOut=true", waitRes, got.failed, got.text)
	}

	// Wakeup on FactAskOpened while state stays working.
	ch = make(chan res, 1)
	armings = w.clock.Armings()
	go func() {
		text, failed := callScript("attn_read", fmt.Sprintf(`return session_wait({targets: [%q], timeout: 20})`, target))
		ch <- res{text, failed}
	}()
	if !w.clock.AwaitArmedSince(t.Context(), "session-wait", armings) {
		t.Fatal("session-wait timer was never armed for ask wakeup")
	}
	asked, err := cli.AskOpen(protocol.SessionID(target), "", cacheAsk, "", dir)
	if err != nil {
		t.Fatal(err)
	}
	got = <-ch
	said, _ = scriptAnswer(t, got.text)
	if got.failed || json.Unmarshal([]byte(said), &waitRes) != nil || waitRes.TimedOut || !waitRes.Entries[0].OpenAsk {
		t.Fatalf("session_wait ask wakeup = %+v (failed=%t text=%q), want OpenAsk=true", waitRes, got.failed, got.text)
	}

	// Internal session cannot answer its own ask over the command socket or internal /mcp.
	var selfAns protocol.AskAnswerCommandResult
	if err := cli.RunCommand("ask answer", protocol.SessionID(target), map[string]any{"ask": asked.ID, "note": "self-approve"}, &selfAns); err == nil || !strings.Contains(err.Error(), "only external clients answer asks") {
		t.Fatalf("session self-answering ask = %v, want refusal", err)
	}
	internalCaller := agentToolsCaller{w: w, bearer: agentCredential(t, w, "c."+target)}
	if text, failed := internalCaller.script(t, "attn_do", fmt.Sprintf(`return ask_answer({ask: %q, note: "self-approve"})`, asked.ID)); !failed {
		t.Fatalf("internal /mcp ran ask_answer: %s", text)
	}
	if res := internalCaller.mustCall(t, "skill", map[string]any{"command": "ask_answer"}); !res.IsError {
		t.Fatalf("internal /mcp skill exposed ask_answer: %s", resultText(res))
	}

	// ask answer: cross-profile refused, invalid refused, note-only works, already-answered refused.
	if text, failed := callScript("attn_do", fmt.Sprintf(`return ask_answer({ask: %q, note: "nope"})`, otherAsk.ID)); !failed || !strings.Contains(text, "ask_not_open") {
		t.Fatalf("cross-profile ask_answer = failed=%t text=%q, want ask_not_open", failed, text)
	}
	if text, failed := callScript("attn_do", fmt.Sprintf(`return ask_answer({ask: %q})`, asked.ID)); !failed || !strings.Contains(text, "usage") {
		t.Fatalf("empty ask_answer = failed=%t text=%q, want usage", failed, text)
	}
	ansText, ansFailed := callScript("attn_do", fmt.Sprintf(`return ask_answer({ask: %q, note: "Use Postgres."})`, asked.ID))
	if ansFailed {
		t.Fatalf("note-only ask_answer failed: %s", ansText)
	}
	replied := testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
		for _, a := range m.Asks {
			if a.ID == asked.ID && a.Reply != nil {
				return true
			}
		}
		return false
	})
	foundReply := false
	for _, a := range replied.Asks {
		if a.ID == asked.ID && a.Reply != nil && protocol.Deref(a.Reply.Note) == "Use Postgres." && a.Reply.AnsweredAt != "" {
			foundReply = true
		}
	}
	if !foundReply {
		t.Fatalf("asks_updated missing persisted note reply for %s: %+v", asked.ID, replied.Asks)
	}
	var answeredAsk protocol.AskShowResult
	if err := cli.RunCommand("ask show", protocol.SessionID(target), map[string]any{"ask": asked.ID}, &answeredAsk); err != nil || answeredAsk.Outcome == nil {
		t.Fatalf("answered ask %s shows no outcome: %+v, %v", asked.ID, answeredAsk, err)
	}
	if text, failed := callScript("attn_do", fmt.Sprintf(`return ask_answer({ask: %q, note: "again"})`, asked.ID)); !failed || !strings.Contains(text, "ask_not_open") {
		t.Fatalf("re-answering closed ask = failed=%t text=%q, want ask_not_open", failed, text)
	}

	// Normal structured question answer.
	asked2, err := cli.AskOpen(protocol.SessionID(target), "", cacheAsk, "", dir)
	if err != nil {
		t.Fatal(err)
	}
	qKey := asked2.Parts[1].Question.Key
	ans2Text, ans2Failed := callScript("attn_do", fmt.Sprintf(`return ask_answer({ask: %q, answers: [{key: %q, picked: ["Postgres"]}]})`, asked2.ID, qKey))
	if ans2Failed {
		t.Fatalf("structured ask_answer failed: %s", ans2Text)
	}
	replied2 := testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
		for _, a := range m.Asks {
			if a.ID == asked2.ID && a.Reply != nil {
				return true
			}
		}
		return false
	})
	foundReply2 := false
	for _, a := range replied2.Asks {
		if a.ID == asked2.ID && a.Reply != nil && len(a.Reply.Answers) == 1 && len(a.Reply.Answers[0].Picked) == 1 && a.Reply.Answers[0].Picked[0] == "Postgres" {
			foundReply2 = true
		}
	}
	if !foundReply2 {
		t.Fatalf("asks_updated missing structured reply for %s: %+v", asked2.ID, replied2.Asks)
	}
	var answeredAsk2 protocol.AskShowResult
	if err := cli.RunCommand("ask show", protocol.SessionID(target), map[string]any{"ask": asked2.ID}, &answeredAsk2); err != nil || answeredAsk2.Outcome == nil {
		t.Fatalf("structured answered ask %s shows no outcome: %+v, %v", asked2.ID, answeredAsk2, err)
	}

	// Wakeup on state transition to waiting_input.
	ch = make(chan res, 1)
	armings = w.clock.Armings()
	go func() {
		text, failed := callScript("attn_read", fmt.Sprintf(`return session_wait({targets: [%q], timeout: 20})`, target))
		ch <- res{text, failed}
	}()
	if !w.clock.AwaitArmedSince(t.Context(), "session-wait", armings) {
		t.Fatal("session-wait timer was never armed for waiting_input wakeup")
	}
	if err := cli.UpdateStateFromHookEvidence(protocol.TerminalID(w.Terminal(target)), protocol.StateWaitingInput, "", "Stop", ""); err != nil {
		t.Fatal(err)
	}
	got = <-ch
	said, _ = scriptAnswer(t, got.text)
	if got.failed || json.Unmarshal([]byte(said), &waitRes) != nil || waitRes.TimedOut || waitRes.Entries[0].State != string(protocol.SessionStateWaitingInput) {
		t.Fatalf("session_wait waiting_input wakeup = %+v (failed=%t text=%q), want waiting_input", waitRes, got.failed, got.text)
	}

	// wait_past waits until target leaves waiting_input.
	ch = make(chan res, 1)
	armings = w.clock.Armings()
	go func() {
		text, failed := callScript("attn_read", fmt.Sprintf(`return session_wait({targets: [%q], timeout: 20, wait_past: "waiting_input"})`, target))
		ch <- res{text, failed}
	}()
	if !w.clock.AwaitArmedSince(t.Context(), "session-wait", armings) {
		t.Fatal("session-wait timer was never armed for wait_past wakeup")
	}
	if err := cli.UpdateStateFromHookEvidence(protocol.TerminalID(w.Terminal(target)), protocol.StateWorking, "", "user_prompt_submit", "next"); err != nil {
		t.Fatal(err)
	}
	got = <-ch
	said, _ = scriptAnswer(t, got.text)
	if got.failed || json.Unmarshal([]byte(said), &waitRes) != nil || waitRes.TimedOut || !waitRes.Entries[0].Changed {
		t.Fatalf("session_wait wait_past wakeup = %+v (failed=%t text=%q), want Changed=true", waitRes, got.failed, got.text)
	}

	// Wakeup on close while working, and immediate closed return afterwards.
	ch = make(chan res, 1)
	armings = w.clock.Armings()
	go func() {
		text, failed := callScript("attn_read", fmt.Sprintf(`return session_wait({targets: [%q], timeout: 20})`, target))
		ch <- res{text, failed}
	}()
	if !w.clock.AwaitArmedSince(t.Context(), "session-wait", armings) {
		t.Fatal("session-wait timer was never armed for close wakeup")
	}
	if err := cli.Unregister(protocol.SessionID(target)); err != nil {
		t.Fatal(err)
	}
	got = <-ch
	said, _ = scriptAnswer(t, got.text)
	if got.failed || json.Unmarshal([]byte(said), &waitRes) != nil || waitRes.TimedOut || !waitRes.Entries[0].Closed || waitRes.Entries[0].State != "closed" {
		t.Fatalf("session_wait close wakeup = %+v (failed=%t text=%q), want Closed=true", waitRes, got.failed, got.text)
	}
	closedText, closedFailed := callScript("attn_read", fmt.Sprintf(`return session_wait({targets: [%q], timeout: 20})`, target))
	said, _ = scriptAnswer(t, closedText)
	if closedFailed || json.Unmarshal([]byte(said), &waitRes) != nil || waitRes.TimedOut || !waitRes.Entries[0].Closed {
		t.Fatalf("session_wait on closed session = %+v (failed=%t text=%q), want immediate Closed=true", waitRes, closedFailed, closedText)
	}
}

func TestClientPairingGuardsAndRevokeAll(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.TrustedApp(), w.Client()
	home := app.SelectedProfile()
	side := createProfile(app, "Side")

	// expected_profile_id mismatch refused on Allow, but Deny always succeeds even with mismatched expected_profile_id.
	req, outcome := requestClientPairing(t, w, "GuardTest", protocol.ClientKindMcp)
	wrongProfile := side.ID
	if res := decideClientPairing(t, app, req.ID, true, &wrongProfile); res.Success || !strings.Contains(protocol.Deref(res.Error), "active profile changed") {
		t.Fatalf("expected_profile_id mismatch gave %+v, want active profile changed error", res)
	}
	if res := decideClientPairing(t, app, req.ID, false, &wrongProfile); !res.Success {
		t.Fatalf("deny with stale expected_profile_id failed: %+v", res)
	}
	<-outcome

	// Pair one sender + one MCP client in Home, and one MCP client in Side.
	pairSenderInApp(t, cli, app, "Home Sender")
	pairMCPClientInApp(t, w, app, home, "Home MCP")
	selectProfile(app, string(side.ID))
	sideMCP := pairMCPClientInApp(t, w, app, string(side.ID), "Side MCP")

	// Filter by kind.
	if got := listClients(t, w, home, protocol.Ptr(protocol.ClientKindMcp)); len(got) != 1 || got[0].Name != "Home MCP" {
		t.Fatalf("home mcp clients = %+v, want only Home MCP", got)
	}
	if got := listClients(t, w, home, protocol.Ptr(protocol.ClientKindSender)); len(got) != 1 || got[0].Name != "Home Sender" {
		t.Fatalf("home sender clients = %+v, want only Home Sender", got)
	}
	if got := listClients(t, w, home, nil); len(got) != 2 {
		t.Fatalf("home all clients = %+v, want 2", got)
	}

	// WS sender_unpair enforces trusted app auth and profile guard (app is currently on Side).
	if res := unpairClientsWS(t, w.App(), protocol.SenderUnpairMessage{All: protocol.Ptr(true), ProfileID: protocol.Ptr(protocol.ProfileRef(side.ID))}); res.Success {
		t.Fatalf("untrusted WS client revoked clients: %+v", res)
	}
	if res := unpairClientsWS(t, app, protocol.SenderUnpairMessage{All: protocol.Ptr(true)}); res.Success {
		t.Fatalf("bulk WS revoke without profile_id succeeded: %+v", res)
	}
	if res := unpairClientsWS(t, app, protocol.SenderUnpairMessage{All: protocol.Ptr(true), ProfileID: protocol.Ptr(protocol.ProfileRef(home))}); res.Success {
		t.Fatalf("bulk WS revoke of another profile's clients succeeded: %+v", res)
	}
	if got := listClients(t, w, home, nil); len(got) != 2 {
		t.Fatalf("home clients mutated by refused WS revoke: %+v", got)
	}
	if got := listClients(t, w, string(side.ID), nil); len(got) != 1 {
		t.Fatalf("side clients mutated by refused WS revoke: %+v", got)
	}

	// Matching WS revoke_all revokes only the active profile.
	selectProfile(app, home)
	if res := unpairClientsWS(t, app, protocol.SenderUnpairMessage{All: protocol.Ptr(true), ProfileID: protocol.Ptr(protocol.ProfileRef(home))}); !res.Success {
		t.Fatalf("trusted WS revoke all on Home failed: %+v", res)
	}
	if got := listClients(t, w, home, nil); len(got) != 0 {
		t.Fatalf("home clients after revoke all = %+v, want 0", got)
	}
	if got := listClients(t, w, string(side.ID), nil); len(got) != 1 || got[0].ID != sideMCP.Sender.ID {
		t.Fatalf("side clients after home revoke all = %+v, want %s", got, sideMCP.Sender.ID)
	}
}

func TestAnExternalClientNamesItselfUnlessItPassesOnTheUsersWords(t *testing.T) {
	const outsideAgent = "Duet, the user's agent outside attn"
	pairedWithWorkingClaude := func(t *testing.T) (*world, *client.Client, string, *fakeagent.Run, agentToolsCaller) {
		w, _, cli, session, run := leadAndWorkingClaude(t)
		app := w.TrustedApp()
		setSetting(t, app, "external_mcp_enabled", "true")
		setSetting(t, app, "asks_enabled", "true")
		return w, cli, session, run, externalCaller(w, pairMCPClientInApp(t, w, app, app.SelectedProfile(), "Duet").Token)
	}
	does := func(t *testing.T, ext agentToolsCaller, script string, args ...any) string {
		t.Helper()
		text, failed := ext.script(t, "attn_do", fmt.Sprintf(script, args...))
		if failed {
			t.Fatalf("%s failed: %s", script, text)
		}
		return text
	}

	t.Run("a message that interrupts", func(t *testing.T) {
		_, _, session, run, ext := pairedWithWorkingClaude(t)
		does(t, ext, `return agent_msg({target: %q, text: "Stop the refactor.", interrupt: true})`, session)
		modEvent(t, run, fakeagent.ModEventHeld, "Stop the refactor.")
		run.ModAbortLands()
		if got := run.Prompted(); !strings.Contains(got, "from "+outsideAgent+", "+interruptOrigin+": Stop the refactor.") || strings.Contains(got, "reply:") || run.AsUser {
			t.Fatalf("the agent took %q (as the user: %t), want the client's message under its name", got, run.AsUser)
		}
	})
	t.Run("a message as the user", func(t *testing.T) {
		_, _, session, run, ext := pairedWithWorkingClaude(t)
		const words = "Yes, deploy it to staging."
		does(t, ext, `return agent_msg({target: %q, text: %q, as_user: true})`, session, words)
		modEvent(t, run, fakeagent.ModEventHeld, words)
		run.Reply("Refactored. <!-- attn:state=waiting_input -->")
		if got := run.Prompted(); got != words || !run.AsUser {
			t.Fatalf("the agent took %q (as the user: %t), want the bare words as the user", got, run.AsUser)
		}
	})
	t.Run("a withdrawn ask", func(t *testing.T) {
		w, cli, session, _, ext := pairedWithWorkingClaude(t)
		asked := askFrom(t, cli, protocol.SessionID(session), "", cacheAsk, "Which cache?", w.Path("shop"))
		if text, failed := ext.script(t, "attn_do", fmt.Sprintf(`return ask_close({ask: %q})`, asked.ID)); !failed || !strings.Contains(text, "say why you withdraw") {
			t.Fatalf("withdrawing without a reason gave failed=%t %q, want a refusal", failed, text)
		}
		does(t, ext, `return ask_close({ask: %q, reason: "We dropped the cache."})`, asked.ID)
		var batch protocol.AgentInboxBatchResult
		if err := cli.RunCommand("agent inbox", protocol.SessionID(session), map[string]any{"render": true}, &batch); err != nil {
			t.Fatal(err)
		}
		want := fmt.Sprintf("Duet withdrew the ask %s (\"Which cache?\") from the user, so no answer will come. Why: We dropped the cache.", asked.ID)
		if text := protocol.Deref(batch.Text); !strings.Contains(text, "from "+outsideAgent+": "+want) {
			t.Fatalf("the asker reads\n%s\nwant %q under the client's name", text, want)
		}
	})
	t.Run("an answered ask looked up later and followed up", func(t *testing.T) {
		w, cli, session, _, duet := pairedWithWorkingClaude(t)
		app := w.TrustedApp()
		scout := externalCaller(w, pairMCPClientInApp(t, w, app, app.SelectedProfile(), "Scout").Token)
		const answer = "**1. Which store should keep the cache?**\n\nAnswer: Redis"
		for name, tc := range map[string]struct {
			ext                 agentToolsCaller
			asUser, by, outcome string
		}{
			"by one client":     {duet, "false", "Duet", "Answered by Duet, the user's agent outside attn.\n\n" + answer},
			"by another client": {scout, "false", "Scout", "Answered by Scout, the user's agent outside attn.\n\n" + answer},
			"as the user":       {scout, "true", "", answer},
		} {
			t.Run(name, func(t *testing.T) {
				asked := askFrom(t, cli, protocol.SessionID(session), "", cacheAsk, "Which cache?", w.Path("shop"))
				does(t, tc.ext, `return ask_answer({ask: %q, answers: [{key: %q, picked: ["Redis"]}], as_user: %s})`, asked.ID, asked.Parts[1].Question.Key, tc.asUser)
				shown, err := cli.AskShow(protocol.SessionID(session), asked.ID)
				if err != nil {
					t.Fatal(err)
				}
				if got := protocol.Deref(shown.Outcome); got != tc.outcome {
					t.Errorf("the answered ask shows\n%s\nwant\n%s", got, tc.outcome)
				}
				var followUp protocol.Ask
				if err := cli.RunCommand("ask", protocol.SessionID(session), map[string]any{"markdown": cacheAsk, "re": asked.ID}, &followUp); err != nil {
					t.Fatal(err)
				}
				shown, err = cli.AskShow(protocol.SessionID(session), followUp.ID)
				if err != nil {
					t.Fatal(err)
				}
				if re := shown.Ask.Re; re == nil || protocol.Deref(re.AnsweredBy) != tc.by || protocol.Deref(re.Answer) != answer {
					t.Errorf("the follow-up says of the earlier ask %+v, want it answered by %q", re, tc.by)
				}
			})
		}
	})
	t.Run("an authorization", func(t *testing.T) {
		terminalsEndWithDaemon(t)
		w := newWorld(t, fakeagent.Codex)
		app := w.TrustedApp()
		setSetting(t, app, "external_mcp_enabled", "true")
		repo := newRepo(t, "shop")
		w.SetCodexFolderTrust(repo, "trusted")
		ext := externalCaller(w, pairMCPClientInApp(t, w, app, app.SelectedProfile(), "Duet").Token)
		said, _ := scriptAnswer(t, does(t, ext, `return delegate({brief: "Add a discount field", cwd: %q, agent: "codex", model: "default", branch: "main", reuse_checkout: true, authorization: "You may land on main."})`, repo))
		var started protocol.DelegateResult
		if err := json.Unmarshal([]byte(said), &started); err != nil {
			t.Fatalf("decode delegate: %v (%s)", err, said)
		}
		if prompt := w.Launched(string(started.SessionID)).Prompted(); !strings.Contains(prompt, "set by Duet: You may land on main.") {
			t.Fatalf("the delegated agent was told:\n%s\nwant the authorization and who set it", prompt)
		}
	})
	t.Run("an answer in a bot's chat", func(t *testing.T) {
		pairedWithBot := func(t *testing.T) (*routineWorld, agentToolsCaller) {
			r := newRoutineWorld(t)
			setSetting(t, r.app, "external_mcp_enabled", "true")
			setSetting(t, r.app, "asks_enabled", "true")
			ext := externalCaller(r.world, pairMCPClientInApp(t, r.world, r.world.TrustedApp(), r.app.SelectedProfile(), "Duet").Token)
			does(t, ext, `return session_rename({target: %q, name: "Mail desk"})`, r.bot.SessionID)
			return r, ext
		}
		botReads := func(t *testing.T, r *routineWorld, answer func()) string {
			t.Helper()
			mark := len(r.app.Log())
			answer()
			task := r.world.HeadlessTask()
			task.Answer("On it.")
			turnEnded(r.app, string(r.bot.SessionID), mark)
			return task.Prompt
		}
		for name, tc := range map[string]struct{ asUser, toQuestion, toTell string }{
			"in its own name": {"false", outsideAgent + ", answered \"What first?\": Find renewals", outsideAgent + ", answered \"Three renewals are due.\": Cancel the oldest."},
			"as the user":     {"true", "The user answered \"What first?\": Find renewals", "They added:\n\n> Cancel the oldest."},
		} {
			t.Run(name, func(t *testing.T) {
				r, ext := pairedWithBot(t)
				asked := askFrom(t, r.cli, r.bot.SessionID, "", firstJobAsk, "What first?", r.world.Path("shop"))
				got := botReads(t, r, func() {
					does(t, ext, `return ask_answer({ask: %q, answers: [{key: "q1", picked: ["Find renewals"]}], as_user: %s})`, asked.ID, tc.asUser)
				})
				if !strings.HasSuffix(got, tc.toQuestion) {
					t.Errorf("the bot was given %q, want it to end with %q", got, tc.toQuestion)
				}
			})
			t.Run("to what the bot told, "+name, func(t *testing.T) {
				r, ext := pairedWithBot(t)
				var told protocol.Ask
				if err := r.cli.RunCommand("tell", r.bot.SessionID, map[string]any{"markdown": "Three renewals are due."}, &told); err != nil {
					t.Fatal(err)
				}
				got := botReads(t, r, func() {
					does(t, ext, `return ask_answer({ask: %q, note: "Cancel the oldest.", as_user: %s})`, told.ID, tc.asUser)
				})
				if !strings.HasSuffix(got, tc.toTell) {
					t.Errorf("the bot was given %q, want it to end with %q", got, tc.toTell)
				}
			})
		}
	})
}

func TestRevokingAClientEndsItsRunningScript(t *testing.T) {
	for name, end := range map[string]func(t *testing.T, w *world, app *testworld.Peer, client string){
		"revoked": func(t *testing.T, w *world, app *testworld.Peer, client string) {
			if err := revokeClients(t, w, app.SelectedProfile(), client, protocol.Ptr(protocol.ClientKindMcp), false); err != nil {
				t.Fatal(err)
			}
		},
		"turned off": func(t *testing.T, _ *world, app *testworld.Peer, _ string) {
			setSetting(t, app, "external_mcp_enabled", "false")
		},
	} {
		t.Run(name, func(t *testing.T) {
			w := newWorld(t)
			app, cli := w.TrustedApp(), w.Client()
			setSetting(t, app, "external_mcp_enabled", "true")
			const target = "wait-target"
			registerSessions(t, w, cli, target)
			if err := cli.UpdateState(protocol.TerminalID(w.Terminal(target)), string(protocol.SessionStateWorking)); err != nil {
				t.Fatal(err)
			}
			testworld.AwaitSession(app, target, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			seed := plantForTools(t, w)
			paired := pairMCPClientInApp(t, w, app, app.SelectedProfile(), "Duet")
			ext := externalCaller(w, paired.Token)

			answered := make(chan string, 1)
			armings := w.clock.Armings()
			go func() {
				text, _ := ext.script(t, "attn_do", fmt.Sprintf(`let seen; try { seen = session_wait({targets: [%q], timeout: 20}); } catch (e) {} seed_note({seed: %q, text: "written after the end"}); return seen;`, target, seed))
				answered <- text
			}()
			if !w.clock.AwaitArmedSince(t.Context(), "session-wait", armings) {
				t.Fatal("session-wait timer was never armed")
			}
			end(t, w, app, paired.Sender.ID)
			w.clock.Fire("session-wait")
			if text := <-answered; strings.Contains(text, "timed_out") {
				t.Errorf("the client read %q after its access ended", text)
			}
			notes, err := cli.SeedNotes("", seed, client.SeedNotesQuery{})
			if err != nil {
				t.Fatal(err)
			}
			for _, note := range notes.Notes {
				if strings.Contains(note.Body, "written after the end") {
					t.Errorf("the script wrote %+v after its access ended", note)
				}
			}
		})
	}
}

func TestADelegationNamesNoSessionOfAnotherProfileInItsCheckout(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newWorld(t, fakeagent.Codex)
	app := w.TrustedApp()
	setSetting(t, app, "external_mcp_enabled", "true")
	repo := newRepo(t, "shop")
	w.SetCodexFolderTrust(repo, "trusted")
	home := app.SelectedProfile()
	private := createProfile(app, "Private")
	selectProfile(app, string(private.ID))
	hidden := w.Spawn(app, fakeagent.Codex, repo, func(m *protocol.SpawnSessionMessage) { m.ProfileID = private.ID })
	w.Launched(hidden)
	selectProfile(app, home)
	ext := externalCaller(w, pairMCPClientInApp(t, w, app, home, "Duet").Token)
	text, _ := ext.script(t, "attn_do", fmt.Sprintf(`return delegate({brief: "Add a discount field", cwd: %q, agent: "codex", model: "default", branch: "main", reuse_checkout: true})`, repo))
	if !strings.Contains(text, "is used by an active Attn session of another profile; pass --allow-worktree-reuse") || strings.Contains(text, hidden[:8]) {
		t.Errorf("delegating into another profile's checkout gave %q, want a refusal that names no session", text)
	}
}
