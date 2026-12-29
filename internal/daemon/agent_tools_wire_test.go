package daemon_test

import (
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"maps"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/victorarias/attn/internal/catalog"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/script"
	"github.com/victorarias/attn/internal/testworld"
)

type agentToolsCaller struct {
	w        *world
	bearer   string
	headers  map[string]string
	endpoint string
}

func terminalCredential(t *testing.T, w *world, terminal string) string {
	t.Helper()
	return agentCredential(t, w, "t."+terminal)
}

func agentCredential(t *testing.T, w *world, subject string) string {
	t.Helper()
	key, err := os.ReadFile(filepath.Join(w.Dir, "agent-key"))
	if err != nil {
		t.Fatalf("the daemon keeps no agent key: %v", err)
	}
	secret, err := hex.DecodeString(strings.TrimSpace(string(key)))
	if err != nil {
		t.Fatal(err)
	}
	mac := hmac.New(sha256.New, secret)
	mac.Write([]byte(subject))
	return subject + "." + hex.EncodeToString(mac.Sum(nil))
}

func (c agentToolsCaller) RoundTrip(r *http.Request) (*http.Response, error) {
	r = r.Clone(r.Context())
	if c.bearer != "" {
		r.Header.Set("Authorization", "Bearer "+c.bearer)
	}
	for name, value := range c.headers {
		r.Header.Set(name, value)
	}
	return http.DefaultTransport.RoundTrip(r)
}

func (c agentToolsCaller) connect(t *testing.T) (*mcp.ClientSession, error) {
	t.Helper()
	client := mcp.NewClient(&mcp.Implementation{Name: "wire-test", Version: "1"}, nil)
	endpoint := "http://" + c.w.WSAddr + "/mcp"
	if c.endpoint != "" {
		endpoint = c.endpoint
	}
	session, err := client.Connect(context.Background(), &mcp.StreamableClientTransport{Endpoint: endpoint, HTTPClient: &http.Client{Transport: c}}, nil)
	if err == nil {
		t.Cleanup(func() { _ = session.Close() })
	}
	return session, err
}

func (c agentToolsCaller) mustCall(t *testing.T, tool string, args map[string]any) *mcp.CallToolResult {
	t.Helper()
	result, err := c.call(t, tool, args)
	if err != nil {
		t.Fatalf("%s: %v", tool, err)
	}
	return result
}

func resultText(r *mcp.CallToolResult) string {
	var texts []string
	for _, content := range r.Content {
		if text, ok := content.(*mcp.TextContent); ok {
			texts = append(texts, text.Text)
		}
	}
	return strings.Join(texts, "\n")
}

func newestNoteAuthor(t *testing.T, w *world, seed string) (string, string) {
	t.Helper()
	notes, err := w.Client().SeedNotes("", seed, client.SeedNotesQuery{Limit: 1})
	if err != nil {
		t.Fatal(err)
	}
	if len(notes.Notes) == 0 {
		t.Fatalf("seed %s has no notes", seed)
	}
	note := notes.Notes[0]
	return strings.TrimPrefix(string(note.Author.Ref), "session:"), note.Body
}

func plantForTools(t *testing.T, w *world) string {
	t.Helper()
	planted, err := w.Client().SeedPlant("", "Fix the flaky checkout test", "Retry the payment call.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	return planted.ID
}

func TestAgentToolsRefuseACallWithoutThisDaemonsCredential(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	terminal := app.Terminal(session)
	genuine := terminalCredential(t, w, terminal)

	for name, bearer := range map[string]string{
		"no bearer":                     "",
		"a forged signature":            "t." + terminal + "." + strings.Repeat("0", 64),
		"another daemon's credential":   "t." + terminal + "." + hex.EncodeToString(hmac.New(sha256.New, []byte("another key")).Sum(nil)),
		"a credential for a made-up id": "t.terminal-nobody-made." + strings.Repeat("ab", 32),
	} {
		_, err := agentToolsCaller{w: w, bearer: bearer}.connect(t)
		if err == nil || !strings.Contains(err.Error(), "Unauthorized") {
			t.Errorf("%s: connecting gave %v, want 401 Unauthorized", name, err)
		}
	}
	if _, err := (agentToolsCaller{w: w, bearer: genuine}).connect(t); err != nil {
		t.Fatalf("the terminal's own credential was refused: %v", err)
	}
}

func TestAToolCallActsAsTheSessionTheCredentialsTerminalShows(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	seed := plantForTools(t, w)
	first := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	other := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	claude := w.Launched(first)
	agent := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(first))}

	agent.mustCall(t, "seed_note", map[string]any{"seed": seed, "text": "Retries pass."})
	if author, body := newestNoteAuthor(t, w, seed); author != first || body != "Retries pass." {
		t.Errorf("the seed's newest note is %q by %s, want it by %s", body, author, first)
	}

	for _, args := range []map[string]any{
		{"seed": seed, "text": "as the other", "session": other},
		{"seed": seed, "text": "as the other", "session_id": other},
		{"seed": seed, "text": "as the other", "caller_id": app.Terminal(other)},
	} {
		refused := agent.mustCall(t, "seed_note", args)
		if !refused.IsError || !strings.HasPrefix(resultText(refused), "usage: ") {
			t.Errorf("a call naming another session in %v was answered %q, want a usage refusal", args, resultText(refused))
		}
	}
	if author, _ := newestNoteAuthor(t, w, seed); author != first {
		t.Errorf("after the refused calls the newest note is by %s, want still %s", author, first)
	}

	next := clearClaude(app, claude, first)
	agent.mustCall(t, "seed_note", map[string]any{"seed": seed, "text": "After the clear."})
	if author, _ := newestNoteAuthor(t, w, seed); author != string(next.ID) {
		t.Errorf("after /clear the same credential's note is by %s, want %s, the session the terminal shows now", author, next.ID)
	}
}

func TestATerminalsCredentialEndsWithItsTerminalAndOutlivesADaemonRestart(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	seed := plantForTools(t, w)
	kept := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	ended := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	keptTerminal := app.Terminal(kept)
	keptClaude := w.Launched(kept)
	app.TypeLine(kept, "fix the flaky checkout test")
	keptClaude.Prompted()
	keptClaude.Reply("Fixed. <!-- attn:state=idle -->")
	keptCaller := agentToolsCaller{w: w, bearer: terminalCredential(t, w, keptTerminal)}
	endedCaller := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(ended))}
	keptCaller.mustCall(t, "seed_show", map[string]any{"seed": seed})

	app.Send(protocol.KillSessionMessage{Cmd: protocol.CmdKillSession, ID: protocol.SessionID(ended)})
	testworld.Await(app, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool { return string(e.SessionID) == ended })
	if _, err := endedCaller.connect(t); err == nil || !strings.Contains(err.Error(), "Unauthorized") {
		t.Errorf("the ended terminal's credential connected with %v, want 401 Unauthorized", err)
	}

	w.restart()
	app = w.App()
	revive(w, app, fakeagent.Claude, kept, w.Path("shop"))
	if got := app.Terminal(kept); got != keptTerminal {
		t.Fatalf("after a restart %s runs in terminal %s, want %s", kept, got, keptTerminal)
	}
	keptCaller.mustCall(t, "seed_note", map[string]any{"seed": seed, "text": "After the restart."})
	if author, _ := newestNoteAuthor(t, w, seed); author != kept {
		t.Errorf("after a restart the credential's note is by %s, want %s", author, kept)
	}
}

func TestAgentToolsAnswerEachPostAloneWithOneJSONBodyAndRefuseAStream(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	seed := plantForTools(t, w)
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	bearer := terminalCredential(t, w, app.Terminal(session))
	send := func(method, body string) (*http.Response, string) {
		t.Helper()
		req, err := http.NewRequest(method, "http://"+w.WSAddr+"/mcp", strings.NewReader(body))
		if err != nil {
			t.Fatal(err)
		}
		req.Header.Set("Authorization", "Bearer "+bearer)
		req.Header.Set("Content-Type", "application/json")
		req.Header.Set("Accept", "application/json, text/event-stream")
		resp, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer resp.Body.Close()
		data, err := io.ReadAll(resp.Body)
		if err != nil {
			t.Fatal(err)
		}
		return resp, string(data)
	}

	resp, body := send(http.MethodPost, `{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"attn_do","arguments":{"script":"seed_note({seed: '`+seed+`', text: 'Without a handshake.'})"}}}`)
	var reply struct {
		ID     int `json:"id"`
		Result struct {
			IsError bool `json:"isError"`
		} `json:"result"`
	}
	if err := json.Unmarshal([]byte(body), &reply); err != nil || resp.StatusCode != http.StatusOK || resp.Header.Get("Content-Type") != "application/json" || reply.ID != 1 || reply.Result.IsError {
		t.Fatalf("a tools/call with no initialize before it answered %d %q with %q (%v), want one JSON reply to id 1", resp.StatusCode, resp.Header.Get("Content-Type"), body, err)
	}
	if id := resp.Header.Get("Mcp-Session-Id"); id != "" {
		t.Errorf("the server named session %q, want no session", id)
	}
	if author, text := newestNoteAuthor(t, w, seed); author != session || text != "Without a handshake." {
		t.Errorf("the seed's newest note is %q by %s, want the call's note by %s", text, author, session)
	}

	if resp, _ := send(http.MethodPost, `{"jsonrpc":"2.0","method":"notifications/initialized"}`); resp.StatusCode != http.StatusAccepted {
		t.Errorf("a notification answered %d, want 202 Accepted", resp.StatusCode)
	}
	if resp, body := send(http.MethodPost, `{"jsonrpc":"2.0","id":"probe","method":"server/discover","params":{}}`); resp.StatusCode != http.StatusOK || !strings.Contains(body, `"code":-32601`) {
		t.Errorf("server/discover answered %d %q, want -32601, which makes Claude Code fall back to initialize", resp.StatusCode, body)
	}
	for _, method := range []string{http.MethodGet, http.MethodDelete} {
		if resp, _ := send(method, ""); resp.StatusCode != http.StatusMethodNotAllowed || resp.Header.Get("Allow") != http.MethodPost {
			t.Errorf("%s answered %d with Allow %q, want 405 and Allow POST", method, resp.StatusCode, resp.Header.Get("Allow"))
		}
	}
}

func TestALaunchedClaudeCallsTheToolsAsItsSessionWithACredentialOnlyItsEnvironmentHolds(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	seed := plantForTools(t, w)
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	claude := w.Launched(session)
	agent := launchedToolsCaller(t, w, claude)
	for _, arg := range claude.Argv {
		if strings.Contains(arg, agent.bearer) {
			t.Fatalf("claude's argv holds the credential in %q", arg)
		}
	}
	settings, _ := flagValue(claude.Argv, "--settings")
	var parsed struct {
		Permissions struct{ Allow []string } `json:"permissions"`
	}
	want := []string{"mcp__attn__attn_record", "mcp__attn__skill", "mcp__attn__ask", "mcp__attn__tell", "mcp__attn__say", "mcp__attn__ask_answer", "mcp__attn__ask_pass", "mcp__attn__bot_msg"}
	if err := json.Unmarshal([]byte(settings), &parsed); err != nil || !slices.Equal(parsed.Permissions.Allow, want) {
		t.Errorf("claude launched with --settings allowing %v (%v), want %v", parsed.Permissions.Allow, err, want)
	}

	agent.mustCall(t, "seed_note", map[string]any{"seed": seed, "text": "From the launched claude."})
	if author, body := newestNoteAuthor(t, w, seed); author != session || body != "From the launched claude." {
		t.Errorf("the seed's newest note is %q by %s, want it by %s", body, author, session)
	}
}

func launchedToolsCaller(t *testing.T, w *world, claude *fakeagent.Run) agentToolsCaller {
	t.Helper()
	raw, ok := flagValue(claude.Argv, "--mcp-config")
	if !ok {
		t.Fatalf("claude launched as %q, want --mcp-config", claude.Argv)
	}
	var config struct {
		MCPServers map[string]struct {
			Type    string            `json:"type"`
			URL     string            `json:"url"`
			Headers map[string]string `json:"headers"`
			Timeout int64             `json:"timeout"`
		} `json:"mcpServers"`
	}
	if err := json.Unmarshal([]byte(raw), &config); err != nil {
		t.Fatalf("--mcp-config %s: %v", raw, err)
	}
	server, ok := config.MCPServers["attn"]
	if !ok || server.Type != "http" {
		t.Fatalf("--mcp-config %s, want an http server named attn", raw)
	}
	if server.Timeout != 60_000 {
		t.Errorf("--mcp-config %s, want Claude Code to wait 60 s for a call, which ends after 50", raw)
	}
	authorization := os.Expand(server.Headers["Authorization"], func(name string) string {
		for _, entry := range claude.Env {
			if key, value, _ := strings.Cut(entry, "="); key == name {
				return value
			}
		}
		t.Fatalf("the Authorization header names $%s, which claude's environment lacks", name)
		return ""
	})
	bearer, ok := strings.CutPrefix(authorization, "Bearer ")
	if !ok || bearer == "" {
		t.Fatalf("the Authorization header expands to %q, want a bearer credential", authorization)
	}
	return agentToolsCaller{w: w, bearer: bearer, endpoint: server.URL}
}

var (
	rowReading = regexp.MustCompile(`(?m)^- .+ \(([a-z, -]+)\)(?:$|\. )`)
	rowNeed    = regexp.MustCompile(`(?m)^- ([A-Z][^:\n]+): `)
)

func TestTheIntentMapNamesEveryReferenceTheCLIMapNames(t *testing.T) {
	t.Setenv(fakeagent.PlugCapabilitiesEnv, "launch_instructions")
	w := newWorld(t, fakeagent.Claude, fakeagent.Plug)
	app := w.App()
	awaitTerminalOffered(app, "plug")
	agent := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(w.Spawn(app, fakeagent.Claude, w.Path("shop"))))}
	session, err := agent.connect(t)
	if err != nil {
		t.Fatal(err)
	}
	bundled := strings.Fields(resultText(agent.mustCall(t, "skill", map[string]any{"list": true})))

	references := func(list string) []string {
		var names []string
		for _, row := range rowReading.FindAllStringSubmatch(list, -1) {
			names = append(names, strings.Split(row[1], ", ")...)
		}
		return names
	}
	shellLaunch, _ := flagValue(w.Launched(w.Spawn(app, fakeagent.Plug, w.Path("shell"))).Argv, "--append-system-prompt")
	instructions := session.InitializeResult().Instructions
	intentMap := references(instructions)
	if len(intentMap) == 0 {
		t.Fatalf("the intent map names no reference:\n%s", instructions)
	}
	cliMap := references(shellLaunch)
	for _, name := range intentMap {
		if !slices.Contains(cliMap, name) {
			t.Errorf("the intent map names %q and a launch without attn's tools does not: %v", name, cliMap)
		}
	}
	for _, name := range cliMap {
		if topic, guide := strings.CutPrefix(name, "guide "); guide {
			if page := agent.mustCall(t, "guide", map[string]any{"topic": topic}); page.IsError {
				t.Errorf("the map names guide topic %q, which the guide refuses: %s", topic, resultText(page))
			}
		} else if !slices.Contains(bundled, name) {
			t.Errorf("the map names reference %q, which attn does not bundle: %v", name, bundled)
		}
	}

	setSetting(t, app, "artifacts_enabled", "false")
	if session, err = agent.connect(t); err != nil {
		t.Fatal(err)
	}
	needs := func(list string) []string {
		var rows []string
		for paragraph := range strings.SplitSeq(list, "\n\n") {
			if strings.Contains(paragraph, "(garden)") {
				for _, row := range rowNeed.FindAllStringSubmatch(paragraph, -1) {
					rows = append(rows, row[1])
				}
			}
		}
		return rows
	}
	const throughTools, inAShell = "seed_ready, seed_show, seed_tend (garden)", "`attn seed <ready|show|tend>` (garden)"
	want := needs(session.InitializeResult().Instructions)
	for _, printed := range []struct{ by, text, spelling, other string }{
		{"skill()", resultText(agent.mustCall(t, "skill", map[string]any{})), throughTools, inAShell},
		{"attn skill", w.program().Attn("skill").Stdout, inAShell, throughTools},
	} {
		if got := needs(printed.text); len(want) == 0 || !slices.Equal(got, want) {
			t.Errorf("%s lists the needs %q, want the intent map's %q", printed.by, got, want)
		}
		if !strings.Contains(printed.text, printed.spelling) || strings.Contains(printed.text, printed.other) {
			t.Errorf("%s does not spell its commands as %q:\n%s", printed.by, printed.spelling, printed.text)
		}
	}
}

func TestALaunchWithoutAttnsToolsListsAFeaturesCommandsOnlyWhileItsSettingIsOn(t *testing.T) {
	t.Setenv(fakeagent.PlugCapabilitiesEnv, "launch_instructions")
	w := newWorld(t, fakeagent.Plug)
	app := w.App()
	awaitTerminalOffered(app, "plug")
	features := map[string][]string{
		"bots_enabled":       {"`attn bot <new|set|remove>`"},
		"modules_enabled":    {"`attn module <guide|pull|push|show>`", "`attn chat place`"},
		"tile_calls_enabled": {"`attn tile <ls|show|call>`"},
		"surfaces_enabled":   {"show a surface (`attn surface guide`)", "`attn surface <open|read|guide|shot>`"},
	}
	check := func(folder, on string) {
		t.Helper()
		launch, _ := flagValue(w.Launched(w.Spawn(app, fakeagent.Plug, w.Path(folder))).Argv, "--append-system-prompt")
		if !strings.Contains(launch, "`attn seed <ready|show|tend>`") {
			t.Fatalf("the launch lists no shell commands:\n%s", launch)
		}
		for setting, commands := range features {
			for _, command := range commands {
				if listed := strings.Contains(launch, command); listed != (setting == on) {
					t.Errorf("with only %q on, the launch lists %s: %v", on, command, listed)
				}
			}
		}
	}
	check("none", "")
	for setting := range features {
		setSetting(t, app, setting, "true")
		check(setting, setting)
		setSetting(t, app, setting, "false")
	}
}

func TestAttnsInstructionsSendAnAgentThatNeedsADecisionToAnAskBeforeTheyOfferASurface(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	agent := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(w.Spawn(app, fakeagent.Claude, w.Path("shop"))))}
	opening := func() string {
		session, err := agent.connect(t)
		if err != nil {
			t.Fatal(err)
		}
		return strings.SplitN(session.InitializeResult().Instructions, "\n", 2)[0]
	}
	const ask = "When you need a decision or an answer from the user, open an ask"

	if off := opening(); !strings.HasPrefix(off, ask) || strings.Contains(off, "show a surface") {
		t.Fatalf("with surfaces off, the instructions do not open with the ask alone:\n%s", off)
	}
	setSetting(t, app, "surfaces_enabled", "true")
	if on := opening(); !strings.HasPrefix(on, ask) || !strings.Contains(on, "show a surface") {
		t.Fatalf("with surfaces on, the instructions do not open with the ask and then offer a surface:\n%s", on)
	}
}

func TestAttnsInstructionsOfferAnArtifactBetweenTheAskAndTheSurfaceOnlyWhileArtifactsAreOn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	agent := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(w.Spawn(app, fakeagent.Claude, w.Path("shop"))))}
	instructions := func() string {
		session, err := agent.connect(t)
		if err != nil {
			t.Fatal(err)
		}
		return session.InitializeResult().Instructions
	}
	const artifact = "For a web page to try, icons or a scroll area, use attn's `artifact_publish`, not your harness's Artifact tool unless the user asks."
	setSetting(t, app, "surfaces_enabled", "true")

	on := instructions()
	opening := strings.SplitN(on, "\n", 2)[0]
	ask, offer, surface := strings.Index(opening, "open an ask"), strings.Index(opening, artifact), strings.Index(opening, "show a surface")
	if ask < 0 || offer < ask || surface < offer {
		t.Fatalf("with artifacts on, the instructions do not open with the ask, then the artifact, then the surface:\n%s", opening)
	}
	if !strings.Contains(on, "artifact_publish, artifact_withdraw (artifacts)") {
		t.Fatalf("with artifacts on, no row sends the agent to the artifacts reference:\n%s", on)
	}
	if reference := resultText(agent.mustCall(t, "skill", map[string]any{"reference": "artifacts"})); !strings.HasPrefix(reference, "# Artifacts\n") {
		t.Fatalf("the artifacts reference the row names is not bundled:\n%s", reference)
	}

	setSetting(t, app, "artifacts_enabled", "false")
	if off := instructions(); strings.Contains(off, artifact) || strings.Contains(off, "(artifacts)") {
		t.Fatalf("with artifacts off, the instructions still offer an artifact:\n%s", off)
	}
}

func TestAClientWhoseLaunchCarriesTheMapGetsTheSameToolsWithoutASecondCopyOfIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	seed := plantForTools(t, w)
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	served := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(session))}
	atLaunch := served
	atLaunch.endpoint = "http://" + w.WSAddr + "/mcp?map=launch"

	type opened struct {
		instructions string
		tools        string
		err          error
	}
	open := func(c agentToolsCaller) opened {
		client, err := c.connect(t)
		if err != nil {
			return opened{err: err}
		}
		listed, err := client.ListTools(context.Background(), nil)
		if err != nil {
			return opened{err: err}
		}
		tools, err := json.Marshal(listed.Tools)
		return opened{instructions: client.InitializeResult().Instructions, tools: string(tools), err: err}
	}
	const pairs = 8
	results := [2][pairs]opened{}
	var clients sync.WaitGroup
	for i := range pairs {
		clients.Go(func() { results[0][i] = open(served) })
		clients.Go(func() { results[1][i] = open(atLaunch) })
	}
	clients.Wait()
	want := results[0][0]
	if want.err != nil || !strings.Contains(want.instructions, "seed_show") {
		t.Fatalf("the default endpoint opened with %+v, want the map", want)
	}
	for i := range pairs {
		if got := results[0][i]; got != want {
			t.Errorf("client %d of the default endpoint got %+v, want %+v", i, got, want)
		}
		if got := results[1][i]; got.err != nil || got.instructions != "" || got.tools != want.tools {
			t.Errorf("client %d whose launch carries the map got %+v, want no instructions and the tools %s", i, got, want.tools)
		}
	}

	atLaunch.mustCall(t, "seed_note", map[string]any{"seed": seed, "text": "Read the map at launch."})
	if author, _ := newestNoteAuthor(t, w, seed); author != session {
		t.Errorf("the note is by %s, want %s", author, session)
	}
	if _, err := (agentToolsCaller{w: w, endpoint: atLaunch.endpoint}).connect(t); err == nil || !strings.Contains(err.Error(), "Unauthorized") {
		t.Errorf("connecting with no credential gave %v, want 401 Unauthorized", err)
	}
}

func TestAClaudeAndEachSubagentItStartsGetTheWholeMapOnce(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	served := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(session))}
	mapFrom := func(c agentToolsCaller) string {
		t.Helper()
		client, err := c.connect(t)
		if err != nil {
			t.Fatal(err)
		}
		return client.InitializeResult().Instructions
	}
	requireMapOnce := func(who, want, guidance, endpoint string, argv []string) {
		t.Helper()
		if n := strings.Count(guidance, want); want == "" || n != 1 {
			t.Errorf("%s starts with the map %d times in %q, want once", who, n, guidance)
		}
		if again := mapFrom(agentToolsCaller{w: w, bearer: served.bearer, endpoint: endpoint}); again != "" {
			t.Errorf("%s gets the map from attn's server too: %q", who, again)
		}
		settings, _ := flagValue(argv, "--settings")
		for _, agentType := range []string{"general-purpose", "Explore", "Plan", "release-checker"} {
			if got := strings.Join(fakeagent.ClaudeSubagentContext(t, settings, agentType), ""); got != want {
				t.Errorf("a %s subagent of %s starts with %q, want the map %q", agentType, who, got, want)
			}
		}
		if got := fakeagent.ClaudeSubagentContext(t, settings, "fork"); len(got) != 0 {
			t.Errorf("a fork of %s, which has the map from its parent's prompt, gets %q too", who, got)
		}
	}

	terminal := w.Launched(session)
	requireMapOnce("a terminal", mapFrom(served), launchGuidance(t, w, terminal), launchedToolsCaller(t, w, terminal).endpoint, terminal.Argv)
	if snapshot, _ := flagValue(terminal.Argv, "--system-prompt-snapshot"); snapshot != "off" {
		t.Errorf("a terminal launched Claude with --system-prompt-snapshot %q, want off, or a resumed conversation keeps the instructions it started with", snapshot)
	}

	chat := claudeChatFake().idle(t, w, app)
	chatEndpoint := func(task *fakeagent.HeadlessTask) string {
		t.Helper()
		var servers map[string]struct {
			URL string `json:"url"`
		}
		if err := json.Unmarshal(task.MCPServers, &servers); err != nil {
			t.Fatalf("the chat's MCP servers %s: %v", task.MCPServers, err)
		}
		return servers["attn"].URL
	}
	mark := sendToChat(t, app, chat, "words-1", "hello")
	first := w.HeadlessTask()
	before := mapFrom(served)
	requireMapOnce("a chat", before, first.Instructions, chatEndpoint(first), first.Argv)
	ended := w.PauseAt(pausepoint.ChatRunEndReported)
	first.Answer("hi")
	ended.Await()
	resting := w.PauseAt(pausepoint.StreamJSONBatchCommitted)
	ended.Release()
	turnEnded(app, chat, mark)
	resting.Await()

	setSetting(t, app, "bots_enabled", "true")
	resting.Release()
	first.AwaitExited()
	mark = sendToChat(t, app, chat, "words-2", "and now?")
	second := w.HeadlessTask()
	after := mapFrom(served)
	if after == before {
		t.Fatal("turning bots on left the map as it was")
	}
	requireMapOnce("a chat after bots were turned on", after, second.Instructions, chatEndpoint(second), second.Argv)
	second.Answer("done")
	turnEnded(app, chat, mark)
}

func TestTheServerOffersExactlyFiveToolsEachWholeInTheFirstRequest(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	agent := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(w.Spawn(app, fakeagent.Claude, w.Path("shop"))))}
	session, err := agent.connect(t)
	if err != nil {
		t.Fatal(err)
	}
	listed, err := session.ListTools(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	const claudeCodeKeeps = 4096
	onlyReads := map[string]bool{"attn_do": false, "attn_record": false, "ask": false, "tell": false, "skill": true}
	var names []string
	for _, tool := range listed.Tools {
		names = append(names, tool.Name)
		if tool.Meta["anthropic/alwaysLoad"] != true {
			t.Errorf("%s is not marked to be in every request", tool.Name)
		}
		if size := tool.Meta["anthropic/maxResultSizeChars"]; size != float64(script.ResultText) {
			t.Errorf("%s tells Claude Code it answers up to %v characters, want %d", tool.Name, size, script.ResultText)
		}
		if length := len([]rune(tool.Description)); length == 0 || length > claudeCodeKeeps {
			t.Errorf("the description of %s is %d characters; Claude Code keeps %d", tool.Name, length, claudeCodeKeeps)
		}
		if tool.Annotations == nil || tool.Annotations.ReadOnlyHint != onlyReads[tool.Name] {
			t.Errorf("%s is annotated %+v, want it to only read: %t", tool.Name, tool.Annotations, onlyReads[tool.Name])
		}
	}
	if slices.Sort(names); !slices.Equal(names, slices.Sorted(maps.Keys(onlyReads))) {
		t.Errorf("the server offers %v, want exactly %v", names, slices.Sorted(maps.Keys(onlyReads)))
	}

	written, err := catalog.Builtin()
	if err != nil {
		t.Fatal(err)
	}
	features := written.InstructionSettings()
	for _, off := range append([]string{"none"}, features...) {
		for _, key := range features {
			setSetting(t, app, key, strconv.FormatBool(key != off))
		}
		session, err := agent.connect(t)
		if err != nil {
			t.Fatal(err)
		}
		if got, want := session.InitializeResult().Instructions, written.Instructions(func(key string) bool { return key != off }); got != want {
			t.Errorf("with %s of %v off, the server's instructions are\n%s\nwant every row and note the catalog has for the rest:\n%s", off, features, got, want)
		}
	}
}
