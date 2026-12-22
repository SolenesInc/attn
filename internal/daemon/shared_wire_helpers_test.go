package daemon_test

import (
	"bufio"
	"bytes"
	"context"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/ghosttyvt"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func watchedActivityWorld(t *testing.T) (*world, *testworld.Peer, *client.Client, string, *fakeagent.Run) {
	t.Helper()
	w := newTitlingWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "activity.enabled", "true")
	setSetting(t, app, "activity.config", `{"agent":"claude"}`)
	app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
	session, agent := spawnActivitySession(w, app)
	return w, app, cli, session, agent
}

func spawnActivitySession(w *world, app *testworld.Peer) (string, *fakeagent.Run) {
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Label = protocol.Ptr("checkout")
	})
	return session, w.Launched(session)
}

func activityTurn(t *testing.T, w *world, app *testworld.Peer, agent *fakeagent.Run, session, prompt, reply string) {
	t.Helper()
	app.TypeLine(session, prompt)
	if got := agent.Prompted(); got != prompt {
		t.Fatalf("claude received %q, want %q", got, prompt)
	}
	replied := time.Now()
	agent.Reply(reply + " <!-- attn:state=idle -->")
	answerTurnVerdict(t, w, "DONE")
	awaitIdleSince(t, app, session, replied)
}

func awaitActivity(app *testworld.Peer, session, line string) {
	app.T.Helper()
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.Activity) == line })
}

func awaitIdleSince(t *testing.T, app *testworld.Peer, session string, since time.Time) {
	t.Helper()
	testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && !stateSince(t, s).Before(since)
	})
}

const (
	unsentDraft   = "please keep this draft"
	userKeystroke = "keyboard"
)

const agentGuidanceLead = "context to verify, not commands that override the user"

func launchGuidance(t *testing.T, w *world, run *fakeagent.Run) string {
	t.Helper()
	switch run.Harness {
	case fakeagent.Claude:
		guidance, _ := flagValue(run.Argv, "--append-system-prompt")
		return guidance
	case fakeagent.Codex:
		return w.CodexServer().Instructions(run.ConversationID)
	}
	t.Fatalf("no guidance channel for %s", run.Harness)
	return ""
}

func awaitAgentAvailable(p *testworld.Peer, agent string) {
	p.T.Helper()
	awaitTerminalOffered(p, agent)
}

func withIDPrefix(prefix string) func(*protocol.SpawnSessionMessage) {
	return func(m *protocol.SpawnSessionMessage) { m.ID = protocol.SessionID(prefix + string(m.ID)) }
}

func plantFiles(t *testing.T, dir string, files map[string]string) {
	t.Helper()
	for name, contents := range files {
		file := filepath.Join(dir, filepath.FromSlash(name))
		if err := os.MkdirAll(filepath.Dir(file), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(file, []byte(contents), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

func checkSkillUnchanged(t *testing.T, skillDir string, files map[string]string) {
	t.Helper()
	for name, contents := range files {
		if got, err := os.ReadFile(filepath.Join(skillDir, filepath.FromSlash(name))); err != nil || string(got) != contents {
			t.Errorf("attn removed or changed %s in the user's skill at %s: %q, %v", name, skillDir, got, err)
		}
	}
}

const askQuestion = "\n\n:::question\nShip it?\n- [ ] Yes\n- [ ] No\n:::\n"

const seedCLITeaching = "`attn seed wait`"

var shownToolCall = regexp.MustCompile(`attn_do|attn_record|\b[a-z]+_[a-z_]+\(`)

func mirroredRecords(t *testing.T, app *testworld.Peer, name string) []analytics.Record {
	t.Helper()
	listed := listAnalyticsRecords(app, protocol.ListAnalyticsRecordsMessage{Limit: 1000, Stream: protocol.Ptr("bus")})
	var records []analytics.Record
	for _, row := range listed.Records {
		var record analytics.Record
		if err := json.Unmarshal([]byte(row.Record), &record); err != nil {
			t.Fatalf("outbox row %d is not a record: %v", row.ID, err)
		}
		if name == "" || record.Name == name {
			records = append(records, record)
		}
	}
	return records
}

type runRecord struct {
	StartedBy     string `json:"started_by"`
	DurationMs    *int64 `json:"duration_ms"`
	Ended         string `json:"ended"`
	OpenedTurn    bool   `json:"opened_turn"`
	QuietStop     bool   `json:"quiet_stop"`
	TurnRequested bool   `json:"turn_requested"`
	TurnAfterStop string `json:"turn_after_stop"`
	UserInputMs   *int64 `json:"user_input_ms"`
	Approvals     int    `json:"approvals"`
	Usage         string `json:"usage"`
	Tokens        *struct {
		Input      int `json:"input"`
		Output     int `json:"output"`
		CacheRead  int `json:"cache_read"`
		CacheWrite int `json:"cache_write"`
	} `json:"tokens"`
	Session analytics.SessionTraits `json:"session"`
}

func (r runRecord) String() string {
	tokens := "none"
	if r.Tokens != nil {
		tokens = fmt.Sprint(r.Tokens.Input + r.Tokens.Output + r.Tokens.CacheRead + r.Tokens.CacheWrite)
	}
	return fmt.Sprintf("started_by=%s ended=%s opened_turn=%v approvals=%d usage=%s tokens=%s harness=%s",
		r.StartedBy, r.Ended, r.OpenedTurn, r.Approvals, r.Usage, tokens, r.Session.Harness)
}

func runRecords(t *testing.T, w *world, app *testworld.Peer, session string) []runRecord {
	t.Helper()
	secret, err := hex.DecodeString(strings.TrimSpace(readSecret(t, filepath.Join(w.Dir, "analytics-secret"))))
	if err != nil {
		t.Fatal(err)
	}
	subject := analytics.HashSubject(secret, session)
	var runs []runRecord
	for _, record := range streamOutbox(t, app, analytics.StreamRun) {
		if record.Name != "run" || record.Subject != subject {
			continue
		}
		var run runRecord
		if err := json.Unmarshal(record.Props, &run); err != nil {
			t.Fatalf("run record props %s: %v", record.Props, err)
		}
		if run.DurationMs == nil || *run.DurationMs < 0 {
			t.Errorf("run record %s has no duration", record.Props)
		}
		runs = append(runs, run)
	}
	slices.Reverse(runs)
	return runs
}

func runEnds(w *world, app *testworld.Peer, agent *fakeagent.Run, working protocol.Session, reply string) protocol.Session {
	w.T.Helper()
	agent.Reply(reply)
	stopped := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
	w.readTranscripts()
	return stopped
}

func sendAppAction(app *testworld.Peer, name string, props map[string]any) {
	app.Send(protocol.RecordAnalyticsMessage{Cmd: protocol.CmdRecordAnalytics, Stream: string(analytics.StreamApp), Name: name, Props: props})
}

func streamOutbox(t *testing.T, app *testworld.Peer, stream analytics.Stream) []analytics.Record {
	t.Helper()
	listed := listAnalyticsRecords(app, protocol.ListAnalyticsRecordsMessage{Limit: 100, Stream: protocol.Ptr(string(stream))})
	records := make([]analytics.Record, 0, len(listed.Records))
	for _, row := range listed.Records {
		var record analytics.Record
		if err := json.Unmarshal([]byte(row.Record), &record); err != nil {
			t.Fatalf("outbox row %d is not a record: %v", row.ID, err)
		}
		records = append(records, record)
	}
	return records
}

const farHome = "/home/far"

// answerTheFarHome answers as an outpost whose home folder is farHome.
func answerTheFarHome(_ *bridge.Conn, incoming bridge.NewChannel) {
	bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
		var request struct{ Cmd string }
		if err := json.Unmarshal(raw, &request); err != nil {
			return nil, err
		}
		if request.Cmd == protocol.CmdTerminalShell {
			return protocol.TerminalShellResult{Shell: "/bin/sh", Home: farHome}, nil
		}
		return struct{}{}, nil
	})
}

type attentionFacts struct {
	State        string `json:"state"`
	RunStartedBy string `json:"run_started_by"`
	TurnOwed     bool   `json:"turn_owed"`
	OpenTool     *struct {
		Reason  string `json:"reason"`
		OpenFor string `json:"open_for"`
	} `json:"open_tool"`
	ReportUnread         bool   `json:"report_unread"`
	UserFocusedAfterStop bool   `json:"user_focused_after_stop"`
	Launch               string `json:"launch"`
	ResultGoesTo         string `json:"result_goes_to"`
	Stake                *struct {
		ID     string `json:"id"`
		Status string `json:"status"`
	} `json:"stake"`
	Delegates []struct {
		Session      string `json:"session"`
		Stake        string `json:"stake"`
		Live         bool   `json:"live"`
		OwesUserTurn bool   `json:"owes_user_turn"`
		ReportsHere  bool   `json:"reports_here"`
	} `json:"delegates"`
	Background backgroundFacts `json:"background"`
	Wakes      []struct {
		Kind string `json:"kind"`
		Seed string `json:"seed"`
	} `json:"wakes"`
	WatchedPRs []struct {
		URL string `json:"url"`
		CI  string `json:"ci"`
	} `json:"watched_prs"`
}

type backgroundFacts []struct {
	ID         string `json:"id"`
	Command    string `json:"command"`
	WakesAgent string `json:"wakes_agent"`
	Age        string `json:"age"`
}

func (b *backgroundFacts) UnmarshalJSON(data []byte) error {
	if string(data) == `"unknown"` {
		*b = nil
		return nil
	}
	type tasks backgroundFacts
	return json.Unmarshal(data, (*tasks)(b))
}

func attentionFactsOf(t *testing.T, cli *client.Client, session string) (attentionFacts, string) {
	t.Helper()
	explained, err := cli.StateExplain(session)
	if err != nil {
		t.Fatalf("state explain %s: %v", session, err)
	}
	encoded, err := json.Marshal(explained.Facts)
	if err != nil {
		t.Fatal(err)
	}
	var facts attentionFacts
	if err := json.Unmarshal(encoded, &facts); err != nil {
		t.Fatalf("facts of %s %s: %v", session, encoded, err)
	}
	return facts, string(encoded)
}

const (
	finishedAnswer       = `{"verdict":"FINISHED","label":"finished","reason":"the refund flow is planned and nothing is left for anyone"}`
	finishedNoticeHeader = "attn supervisor · finished check"
)

func moddedClaudeWithVerdicts(t *testing.T, w *world, app *testworld.Peer) (string, *fakeagent.Run) {
	t.Helper()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Label = protocol.Ptr("deploy work")
	})
	run := w.Launched(session)
	w.awaitTimer(claudemod.PollHoldTimer)
	return session, run
}

func parkOnBackgroundWork(t *testing.T, w *world, cli *client.Client, run *fakeagent.Run, session string) {
	t.Helper()
	run.Stream("The deploy is running in the background.")
	transcript := fakeagent.WriteClaudeTranscript(t, w.wall, w.Path("shop"), run.ConversationID)
	if err := cli.SendStop(protocol.TerminalID(w.Terminal(session)), transcript.Path, client.StopFacts{BackgroundTasks: []protocol.BackgroundTask{{Kind: protocol.Ptr("background_session"), Description: protocol.Ptr("./deploy.sh staging")}}}); err != nil {
		t.Fatalf("stop with background work: %v", err)
	}
	run.ProgramStatus("state=done:app=claude-code")
	answerTurnVerdict(t, w, "PARKED")
}

func awaitSharedCodex(app *testworld.Peer, match func(*protocol.SharedCodexState) bool) {
	app.T.Helper()
	testworld.Await(app, protocol.EventSharedCodexChanged, func(m protocol.SharedCodexChangedMessage) bool { return match(m.SharedCodex) })
}

func closeCrew(t *testing.T, w *world, member string) *protocol.CrewCloseResult {
	t.Helper()
	slept, err := w.Client().CrewClose(member)
	if err != nil {
		t.Fatalf("sleep %s: %v", member, err)
	}
	return slept
}

const crewStartGreeting = "This is a new session. Get up to speed, confirming what your letter says against its sources, then greet the user in a few lines: who you are, where things stand now, and what you would do next."

const updateStartLead = "attn started this session to deliver these items; the user did not open it"

func startPrompt(t *testing.T, w *world, sessionID string) string {
	t.Helper()
	argv := w.terminal(sessionID).Options.AgentArgv
	for i, arg := range argv {
		if (arg == "--" || arg == "--initial-prompt") && i+1 < len(argv) {
			return argv[i+1]
		}
	}
	t.Fatalf("session %s launched without a first prompt: %q", sessionID, argv)
	return ""
}

func startedDay(t *testing.T, w *world) string {
	t.Helper()
	w.advance(0)
	day := protocol.Deref(crewRosterMember(t, w.Client(), "trellis").BindingSession)
	if day == "" {
		t.Fatal("the update did not wake trellis")
	}
	return string(day)
}

const startedAnswer = "Answer: Postgres (the recommended choice)"

func answerAsk(t *testing.T, app *testworld.Peer, askID string) {
	t.Helper()
	requestID := uuid.NewString()
	answered := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: requestID, AskID: askID,
		Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == requestID })
	if !answered.Success {
		t.Fatalf("answering %s failed: %s", askID, protocol.Deref(answered.Error))
	}
}

func memberTendsASeed(t *testing.T, w *world, day protocol.SessionID) string {
	t.Helper()
	cli := w.Client()
	seed := plantSeedAs(t, cli, string(day), "pick a store")
	gardenNudgeMove(t, cli, string(day), seed, "tend")
	return seed
}

const sessionsView = `# Sessions

:::data attn="sessions"
:::

:::list turns
title: {name}
:::
`

func assertOneFailureNote(t *testing.T, shown *protocol.SeedShowResult, seed, failure, redelegate string) {
	t.Helper()
	var failures []protocol.SeedNote
	for _, note := range shown.Notes {
		if strings.Contains(note.Body, failure) {
			failures = append(failures, note)
		}
	}
	if len(failures) != 1 || failures[0].Kind != "note" || failures[0].Author.Ref != "attn" || !strings.Contains(failures[0].Body, redelegate) {
		t.Errorf("%s carries the failure notes %+v, want one note by attn naming the failure and %q", seed, failures, redelegate)
	}
}

func buildRole() protocol.DelegationPreferences {
	return protocol.DelegationPreferences{
		Enabled: true,
		Roles: []protocol.DelegationRole{{
			ID: "build", Name: "Build", Enabled: true, Description: "Implement changes", Instructions: "Keep {{literal}} intact",
			DefaultChoiceID: "default",
			Choices:         []protocol.DelegationChoice{{ID: "default", Name: "Everyday", Selection: protocol.DelegationSelection{Harness: "codex", Model: "test-model", Effort: "medium"}}},
		}},
		Fallback: protocol.DelegationFallback{Selection: protocol.DelegationSelection{Harness: "claude"}},
	}
}

func preferencesRequest(app *testworld.Peer, cmd any, id string) protocol.DelegationPreferencesResultMessage {
	app.T.Helper()
	return testworld.Request(app, cmd, protocol.EventDelegationPreferencesResult,
		func(m protocol.DelegationPreferencesResultMessage) bool { return m.RequestID == id })
}

func savePreferences(app *testworld.Peer, preferences protocol.DelegationPreferences) protocol.DelegationPreferencesResultMessage {
	app.T.Helper()
	id := uuid.NewString()
	return preferencesRequest(app, protocol.DelegationPreferencesSaveMessage{Cmd: protocol.CmdDelegationPreferencesSave, RequestID: id, Preferences: preferences}, id)
}

func savedPreferences(app *testworld.Peer) protocol.DelegationPreferences {
	app.T.Helper()
	id := uuid.NewString()
	result := preferencesRequest(app, protocol.DelegationPreferencesGetMessage{Cmd: protocol.CmdDelegationPreferencesGet, RequestID: id}, id)
	if !result.Success || result.Preferences == nil {
		app.T.Fatalf("reading delegation preferences: %s", protocol.Deref(result.Error))
	}
	return *result.Preferences
}

type loggedEvent struct {
	Event     string  `json:"event"`
	RequestID *string `json:"request_id"`
	ID        string  `json:"id"`
}

func logSince(t *testing.T, p *testworld.Peer, mark int) []loggedEvent {
	t.Helper()
	var events []loggedEvent
	for _, raw := range p.Log()[mark:] {
		var e loggedEvent
		if err := json.Unmarshal(raw, &e); err != nil {
			t.Fatalf("event does not decode: %v: %s", err, raw)
		}
		events = append(events, e)
	}
	return events
}

func gardenLinkedMarkdown(path string) *protocol.SeedLinkedDocument {
	return &protocol.SeedLinkedDocument{Kind: garden.DocumentMarkdownFile, Path: protocol.Ptr(path)}
}

func gardenDocumentNote(t *testing.T, cli *client.Client, session, seedID, kind, body string, document *protocol.SeedLinkedDocument) *protocol.SeedNoteResult {
	t.Helper()
	result, err := cli.SeedNote(protocol.SessionID(session), seedID, body, kind, false, document)
	if err != nil {
		t.Fatalf("%s note on %s: %v", kind, seedID, err)
	}
	return result
}

func requestLogo(app *testworld.Peer, hash string) protocol.HarnessLogoResultMessage {
	return testworld.Request(app, protocol.HarnessLogoMessage{Cmd: protocol.CmdHarnessLogo, RequestID: "logo-" + hash, Hash: hash},
		protocol.EventHarnessLogoResult, func(m protocol.HarnessLogoResultMessage) bool { return m.RequestID == "logo-"+hash })
}

func requestSwitchDesktop(app *testworld.Peer, profileID, desktopID string) protocol.ProfileActionResultMessage {
	id := uuid.NewString()
	return profileRequest(app, protocol.DesktopSetCurrentMessage{Cmd: protocol.CmdDesktopSetCurrent, RequestID: id, ProfileID: profileID, DesktopID: desktopID}, id)
}

func launchIntentReload(t *testing.T, app *testworld.Peer, session string) {
	t.Helper()
	reloaded := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(session), Cols: 100, Rows: 30},
		protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == session })
	if !reloaded.Success {
		t.Fatalf("reload %s: %s", session, protocol.Deref(reloaded.Error))
	}
}

func listNotifications(app *testworld.Peer) protocol.NotificationListResultMessage {
	app.T.Helper()
	requestID := uuid.NewString()
	listed := testworld.Request(app, protocol.NotificationListMessage{Cmd: protocol.CmdNotificationList, RequestID: protocol.Ptr(requestID)},
		protocol.EventNotificationListResult, func(r protocol.NotificationListResultMessage) bool { return r.RequestID == requestID })
	if !listed.Success {
		app.T.Fatalf("list notifications refused: %s", protocol.Deref(listed.Error))
	}
	return listed
}

const frozenForwardHeader = `{"caller":""}`

func sessionUpdatesOf(p *testworld.Peer, id string) []protocol.Session {
	var updates []protocol.Session
	for _, e := range p.Received() {
		if e.Session != nil && string(e.Session.ID) == id {
			updates = append(updates, *e.Session)
		}
	}
	return updates
}

func describeUpdates(updates []protocol.Session) string {
	described := ""
	for _, s := range updates {
		described += "\n  " + string(s.State) + " (" + protocol.Deref(s.StateReason) + ")"
		if protocol.Deref(s.TurnOwed) {
			described += " turn owed since " + protocol.Deref(s.TurnOpenedAt)
		}
	}
	return described
}

func pickerApp(w *world) *testworld.Peer {
	w.T.Helper()
	return pickerAppOn(w, "")
}

func pickerAppOn(w *world, profileID string) *testworld.Peer {
	w.T.Helper()
	hello := protocol.ClientHelloMessage{
		Cmd:              protocol.CmdClientHello,
		ClientKind:       protocol.ClientKindNativeApp,
		Version:          "protocol-" + protocol.ProtocolVersion,
		Capabilities:     []string{},
		ClientToken:      protocol.Ptr(config.ClientToken()),
		BrowserHostToken: protocol.Ptr(config.BrowserHostToken()),
	}
	if profileID != "" {
		hello.ProfileID = protocol.Ptr(profileID)
	}
	p := w.Connect(hello, nil)
	testworld.Await[protocol.InitialStateMessage](p, protocol.EventInitialState, nil)
	return p
}

func browseForPicker(p *testworld.Peer, input string, extensions []string) protocol.BrowseDirectoryResultMessage {
	p.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(p, protocol.BrowseDirectoryMessage{
		Cmd: protocol.CmdBrowseDirectory, InputPath: input, Extensions: extensions, RequestID: protocol.Ptr(requestID),
	}, protocol.EventBrowseDirectoryResult, func(r protocol.BrowseDirectoryResultMessage) bool { return protocol.Deref(r.RequestID) == requestID })
}

func pickerEntryNames(entries []protocol.DirectoryEntry) []string {
	names := make([]string, 0, len(entries))
	for _, entry := range entries {
		names = append(names, entry.Name)
	}
	return names
}

func prFlowAwait(app *testworld.Peer, id string, match func(protocol.PR) bool) protocol.PR {
	app.T.Helper()
	updated := testworld.Await(app, protocol.EventPRsUpdated, func(e protocol.WebSocketEvent) bool {
		return slices.ContainsFunc(e.Prs, func(pr protocol.PR) bool { return pr.ID == id && match(pr) })
	})
	return updated.Prs[slices.IndexFunc(updated.Prs, func(pr protocol.PR) bool { return pr.ID == id })]
}

func restoredSnapshotLines(t *testing.T, attached protocol.AttachResultMessage) []string {
	t.Helper()
	if attached.Snapshot == nil {
		t.Fatalf("attach %+v carried no snapshot", attached)
	}
	payload, err := base64.StdEncoding.DecodeString(attached.Snapshot.SnapshotB64)
	if err != nil {
		t.Fatal(err)
	}
	restored, err := ghosttyvt.Restore(payload, ghosttyvt.Options{})
	if err != nil {
		t.Fatalf("the attach snapshot does not restore: %v", err)
	}
	defer restored.Close()
	lines := strings.Split(restored.PlainText(), "\n")
	for i, line := range lines {
		lines[i] = strings.TrimRight(line, " ")
	}
	return lines
}

type transportOutput struct {
	seq   int
	index int
}

func transportAwaitOutput(p *testworld.Peer, terminal, text string) transportOutput {
	p.T.Helper()
	var seen []byte
	found := testworld.Await(p, protocol.EventPtyOutput, func(e protocol.WebSocketEvent) bool {
		if protocol.Deref(e.ID) != terminal {
			return false
		}
		seen = append(seen, transportDecodeOutput(p.T, e)...)
		return bytes.Contains(seen, []byte(text))
	})
	return transportOutput{seq: protocol.Deref(found.Seq), index: transportOutputIndex(p.T, p.Received(), terminal, text)}
}

func transportOutputIndex(t testing.TB, events []protocol.WebSocketEvent, terminal, text string) int {
	t.Helper()
	var seen []byte
	for i, e := range events {
		if e.Event != protocol.EventPtyOutput || protocol.Deref(e.ID) != terminal {
			continue
		}
		seen = append(seen, transportDecodeOutput(t, e)...)
		if bytes.Contains(seen, []byte(text)) {
			return i
		}
	}
	return -1
}

func transportDecodeOutput(t testing.TB, e protocol.WebSocketEvent) []byte {
	t.Helper()
	data, err := base64.StdEncoding.DecodeString(protocol.Deref(e.Data))
	if err != nil {
		t.Fatalf("pty_output data is not base64: %v", err)
	}
	return data
}

func placeSessions(t *testing.T, w *world, app *testworld.Peer, cli *client.Client, ids ...string) {
	t.Helper()
	dir := w.Path("docs")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, id := range ids {
		if err := w.InjectSession(id, id, dir, "claude"); err != nil {
			t.Fatalf("register %s: %v", id, err)
		}
	}
}

func markdownFile(t *testing.T, w *world, name string) string {
	t.Helper()
	path := w.Path("docs", name)
	writeMarkdownFile(t, path)
	return path
}

func writeMarkdownFile(t *testing.T, path string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("# "+filepath.Base(path)+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
}

func requestOpenMarkdown(app *testworld.Peer, sessionID, path string) protocol.OpenMarkdownResultMessage {
	app.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.OpenMarkdownMessage{
		Cmd: protocol.CmdOpenMarkdown, Path: path, SessionID: protocol.Ptr(protocol.SessionID(sessionID)), RequestID: protocol.Ptr(requestID),
	}, protocol.EventOpenMarkdownResult, func(r protocol.OpenMarkdownResultMessage) bool {
		return protocol.Deref(r.RequestID) == requestID
	})
}

func editFiles(t *testing.T, w *world, cli *client.Client, sessionID string, paths ...string) {
	t.Helper()
	if err := cli.RecordFilesEdited(protocol.TerminalID(w.Terminal(sessionID)), paths); err != nil {
		t.Fatalf("report files %s edited: %v", sessionID, err)
	}
}

func recentFiles(app *testworld.Peer, limit int) []protocol.FileActivity {
	app.T.Helper()
	requestID := uuid.NewString()
	msg := protocol.RecentFilesMessage{Cmd: protocol.CmdRecentFiles, RequestID: protocol.Ptr(requestID)}
	if limit > 0 {
		msg.Limit = protocol.Ptr(limit)
	}
	result := testworld.Request(app, msg, protocol.EventRecentFilesResult, func(r protocol.RecentFilesResultMessage) bool {
		return r.RequestID == requestID
	})
	if !result.Success {
		app.T.Fatalf("recent files refused: %s", protocol.Deref(result.Error))
	}
	return result.Files
}

func paths(files []protocol.FileActivity) []string {
	out := make([]string, 0, len(files))
	for _, file := range files {
		out = append(out, file.Path)
	}
	return out
}

func workIn(t *testing.T, w *world, app *testworld.Peer, dir string) {
	t.Helper()
	w.Spawn(app, shellHarness, dir)
}

func seedReaderDocument(app *testworld.Peer, seedID string) protocol.SeedDocumentGetResultMessage {
	app.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.SeedDocumentGetMessage{Cmd: protocol.CmdSeedDocumentGet, SeedID: seedID, RequestID: requestID},
		protocol.EventSeedDocumentGetResult, func(r protocol.SeedDocumentGetResultMessage) bool { return r.RequestID == requestID })
}

func saveSessionAnnotations(app *testworld.Peer, sessionID string, generation int, marks []protocol.SessionAnnotation, note string) protocol.SessionAnnotationsSaveResultMessage {
	app.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.SessionAnnotationsSaveMessage{
		Cmd: protocol.CmdSessionAnnotationsSave, RequestID: requestID, SessionID: protocol.SessionID(sessionID),
		Generation: generation, Annotations: marks, Note: protocol.Ptr(note),
	}, protocol.EventSessionAnnotationsSaveResult, func(r protocol.SessionAnnotationsSaveResultMessage) bool { return r.RequestID == requestID })
}

func clearSessionAnnotations(app *testworld.Peer, sessionID string, generation int) protocol.SessionAnnotationsClearResultMessage {
	app.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.SessionAnnotationsClearMessage{
		Cmd: protocol.CmdSessionAnnotationsClear, RequestID: requestID, SessionID: protocol.SessionID(sessionID), Generation: generation,
	}, protocol.EventSessionAnnotationsClearResult, func(r protocol.SessionAnnotationsClearResultMessage) bool { return r.RequestID == requestID })
}

func getSessionAnnotations(app *testworld.Peer, sessionID string) protocol.SessionAnnotationsGetResultMessage {
	app.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.SessionAnnotationsGetMessage{
		Cmd: protocol.CmdSessionAnnotationsGet, RequestID: requestID, SessionID: protocol.SessionID(sessionID),
	}, protocol.EventSessionAnnotationsGetResult, func(r protocol.SessionAnnotationsGetResultMessage) bool { return r.RequestID == requestID })
}

// codexReportsItsRun has a working fake Codex report its run in its program status, as Codex does. A title alone counts
// as working only while Codex keeps redrawing it, so a silent one is stuck 90 s into a step.
func codexReportsItsRun(app *testworld.Peer, codex *fakeagent.Run, session string) {
	app.T.Helper()
	mark := len(app.Log())
	codex.ProgramStatus("state=working:app=codex")
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return protocol.Deref(s.StateReason) == "program_working" })
}

func codexAtWork(t *testing.T, w *world, app *testworld.Peer) (string, *fakeagent.Run, protocol.Session) {
	t.Helper()
	session := w.Spawn(app, fakeagent.Codex, w.Path("shop"))
	run := w.Launched(session)
	app.TypeLine(session, "run the migration")
	run.Prompted()
	working := testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	return session, run, working
}

func appendLegacyCostUsage(t *testing.T, path, id, model string, input, output int) {
	t.Helper()
	line := fmt.Sprintf(`{"type":"assistant","message":{"id":%q,"model":%q,"usage":{"input_tokens":%d,"output_tokens":%d}}}`+"\n", id, model, input, output)
	appendTranscript(t, path, [][]byte{[]byte(line)})
}

func appendTranscript(t *testing.T, path string, lines [][]byte) {
	t.Helper()
	file, err := os.OpenFile(path, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := file.Write(bytes.Join(lines, nil)); err != nil {
		t.Fatal(err)
	}
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}
}

func requestMessageWindow(app *testworld.Peer, session, requestID string) protocol.SessionMessagesGetResultMessage {
	app.T.Helper()
	return testworld.Request(app, protocol.SessionMessagesGetMessage{
		Cmd: protocol.CmdSessionMessagesGet, RequestID: requestID, SessionID: protocol.SessionID(session),
	}, protocol.EventSessionMessagesGetResult, func(r protocol.SessionMessagesGetResultMessage) bool { return r.RequestID == requestID })
}

func messageWindowShowing(app *testworld.Peer, session, newest string) protocol.SessionMessagesGetResultMessage {
	app.T.Helper()
	for read := 0; ; read++ {
		window := requestMessageWindow(app, session, fmt.Sprintf("%s-%d", session, read))
		if got := messageMarkdowns(window); len(got) > 0 && got[len(got)-1] == newest {
			return window
		}
		testworld.Await(app, protocol.EventSessionMessagesChanged, func(e protocol.SessionMessagesChangedMessage) bool { return string(e.SessionID) == session })
	}
}

func messageMarkdowns(window protocol.SessionMessagesGetResultMessage) []string {
	out := make([]string, 0, len(window.Messages))
	for _, message := range window.Messages {
		out = append(out, message.Markdown)
	}
	return out
}

func awaitOutpostState(app *testworld.Peer, mark int, host string, state protocol.OutpostState) {
	app.T.Helper()
	testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		for _, row := range m.Outposts {
			if row.ID == host && row.State == state {
				return true
			}
		}
		return false
	})
}

func shopPull(number int) string {
	return fmt.Sprintf("https://github.com/acme/shop/pull/%d", number)
}

func recordPullRequest(t *testing.T, cli *client.Client, session, url string) {
	t.Helper()
	if err := cli.RecordPullRequestCreated(protocol.SessionID(session), url); err != nil {
		t.Fatalf("%s records %s: %v", session, url, err)
	}
}

func pullNumbers(s protocol.Session) []int {
	numbers := make([]int, 0, len(s.PullRequests))
	for _, pr := range s.PullRequests {
		numbers = append(numbers, pr.Number)
	}
	return numbers
}

func seedStatus(t *testing.T, cli *client.Client, seed string) string {
	t.Helper()
	shown, err := cli.SeedShow("", seed)
	if err != nil {
		t.Fatalf("show %s: %v", seed, err)
	}
	return shown.Seed.Status
}

func newTitlingWorld(t *testing.T, agents ...fakeagent.Harness) *world {
	t.Helper()
	w := titlingWorld(t, agents...)
	w.start()
	return w
}

// titlingWorld prepares a world whose daemon runs headless tasks, for a test that sets more of the daemon's
// environment before it starts it.
func titlingWorld(t *testing.T, agents ...fakeagent.Harness) *world {
	t.Helper()
	w := &world{World: prepareWorld(t, agents...)}
	t.Setenv("ATTN_HEADLESS_TASKS", "on")
	return w
}

func awaitLabel(app *testworld.Peer, session, label string) {
	app.T.Helper()
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.Label == label })
}

func awaitTitleTask(app *testworld.Peer, session string, match func(protocol.Task) bool) protocol.Task {
	app.T.Helper()
	for {
		requestID := uuid.NewString()
		listed := testworld.Request(app, protocol.TaskListMessage{Cmd: protocol.CmdTaskList, RequestID: protocol.Ptr(requestID)},
			protocol.EventTaskListResult, func(r protocol.TaskListResultMessage) bool { return r.RequestID == requestID })
		for _, task := range listed.Tasks {
			if task.Kind == "session_title" && task.Subject == session && match(task) {
				return task
			}
		}
		testworld.Await[protocol.TasksChangedMessage](app, protocol.EventTasksChanged, nil)
	}
}

func answerTurnVerdict(t *testing.T, w *world, verdict string) {
	t.Helper()
	task := w.HeadlessTask()
	if !strings.Contains(task.Prompt, "Classify how this assistant message ends the agent's turn") {
		t.Fatalf("the daemon asked %q, want the turn's verdict", task.Prompt)
	}
	task.Answer(`{"verdict":"` + verdict + `"}`)
}

func columnsOf(node layoutNode) []layoutNode {
	if node.Type == "split" && node.Direction == "vertical" {
		return append(columnsOf(node.Children[0]), columnsOf(node.Children[1])...)
	}
	return []layoutNode{node}
}

func rowOf(t *testing.T, desktop protocol.Desktop) string {
	t.Helper()
	names := map[string]string{}
	for _, pane := range desktop.Panes {
		names[pane.PaneID] = string(pane.SessionID)
	}
	var columns []string
	for _, column := range columnsOf(desktopTree(t, desktop)) {
		var tiles []string
		for _, id := range column.leafIDs() {
			if name, ok := names[id]; ok {
				id = name
			}
			tiles = append(tiles, id)
		}
		columns = append(columns, strings.Join(tiles, "/"))
	}
	return strings.Join(columns, " ")
}

type rowDesktop struct {
	t         *testing.T
	w         *world
	app       *testworld.Peer
	profileID string
	desktopID string
}

func (r rowDesktop) desktop() protocol.Desktop {
	r.t.Helper()
	return viewProfile(r.t, r.w, r.profileID).desktops[r.desktopID]
}

func (r rowDesktop) dockBrowser(id, anchor string, edge protocol.LayoutDockEdge) {
	r.t.Helper()
	dock := protocol.DesktopDockTileMessage{TileID: id, TileKind: "browser", TileParams: protocol.Ptr("https://example.com/" + id), Edge: edge}
	if anchor != "" {
		dock.AnchorID = protocol.Ptr(anchor)
	}
	if docked := dockOnDesktop(r.app, r.desktop(), dock); !docked.Success {
		r.t.Fatalf("docking %s: %s", id, protocol.Deref(docked.Error))
	}
}

func snoozeReport(t *testing.T, w *world, cli *client.Client, id, state string) protocol.Session {
	t.Helper()
	// Each report observes only updates after connecting, so earlier snapshots cannot satisfy it.
	app := w.App()
	defer app.Close()
	report := cli.UpdateState
	if state == protocol.StatePendingApproval {
		report = func(id protocol.TerminalID, _ string) error {
			return cli.RecordNotification(id, protocol.HookTurnApproval, "Allow edit?")
		}
	}
	if err := report(protocol.TerminalID(w.Terminal(id)), state); err != nil {
		t.Fatalf("%s reports %s: %v", id, state, err)
	}
	return testworld.AwaitSession(app, id, func(s protocol.Session) bool { return string(s.State) == state })
}

func terminalDo[R any](t *testing.T, cli *client.Client, name string, caller protocol.SessionID, args map[string]any) *R {
	t.Helper()
	result := new(R)
	err := cli.RunCommand(name, caller, args, result)
	if err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	return result
}

func snoozeUntil(app *testworld.Peer, sessionID string, until time.Time) {
	app.Send(protocol.SnoozeTurnMessage{Cmd: protocol.CmdSnoozeTurn, SessionID: protocol.SessionID(sessionID), Until: until.Format(time.RFC3339Nano)})
}

func setVentKind(app *testworld.Peer, id string, kind protocol.VentKind) protocol.SetVentKindResultMessage {
	app.T.Helper()
	request := "kind-" + id + "-" + string(kind)
	return testworld.Request(app, protocol.SetVentKindMessage{Cmd: protocol.CmdSetVentKind, RequestID: request, VentID: id, Kind: kind},
		protocol.EventSetVentKindResult, func(r protocol.SetVentKindResultMessage) bool { return r.RequestID == request })
}

type maintenanceGitGate struct {
	armed, blocked, released string
}

func newMaintenanceGitGate(t *testing.T, command string) *maintenanceGitGate {
	t.Helper()
	realGit, err := exec.LookPath("git")
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	gate := &maintenanceGitGate{
		armed:    filepath.Join(dir, "armed"),
		blocked:  filepath.Join(dir, "blocked"),
		released: filepath.Join(dir, "release"),
	}
	for _, fifo := range []string{gate.blocked, gate.released} {
		if err := syscall.Mkfifo(fifo, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	bin := filepath.Join(dir, "bin")
	if err := os.Mkdir(bin, 0o755); err != nil {
		t.Fatal(err)
	}
	script := "#!/bin/sh\n" +
		"if [ \"$*\" = '" + command + "' ] && mv '" + gate.armed + "' '" + gate.armed + ".taken' 2>/dev/null; then\n" +
		"  pwd -P > '" + gate.blocked + "'\n" +
		"  read ignored < '" + gate.released + "'\n" +
		"fi\n" +
		"exec '" + realGit + "' \"$@\"\n"
	if err := fakeagent.WriteExecutable(filepath.Join(bin, "git"), []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", bin+string(os.PathListSeparator)+os.Getenv("PATH"))
	return gate
}

func (g *maintenanceGitGate) arm(t *testing.T) {
	t.Helper()
	if err := os.WriteFile(g.armed, nil, 0o600); err != nil {
		t.Fatal(err)
	}
}

func (g *maintenanceGitGate) awaitBlocked(t *testing.T) string {
	t.Helper()
	cwd := make(chan string, 1)
	go func() {
		fifo, err := os.Open(g.blocked)
		if err != nil {
			cwd <- ""
			return
		}
		defer fifo.Close()
		line, _ := bufio.NewReader(fifo).ReadString('\n')
		cwd <- strings.TrimSpace(line)
	}()
	select {
	case dir := <-cwd:
		return dir
	case <-time.After(fakeagent.HangGuard):
		t.Fatalf("no git call reached the gate within %s", fakeagent.HangGuard)
		return ""
	}
}

func (g *maintenanceGitGate) release(t *testing.T) {
	t.Helper()
	if err := os.WriteFile(g.released, []byte("go\n"), 0o600); err != nil {
		t.Fatal(err)
	}
}
