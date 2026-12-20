package daemon_test

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"

	"github.com/google/uuid"
	"golang.org/x/crypto/ssh"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func assertRefusalCode(t *testing.T, err error, want string) {
	t.Helper()
	var daemonErr *client.DaemonError
	if !errors.As(err, &daemonErr) || daemonErr.Code != want {
		t.Fatalf("got err=%v, want DaemonError code %q", err, want)
	}
}

func docCollabGet(t *testing.T, app *testworld.Peer, path, host string) protocol.DocCollabResultMessage {
	t.Helper()
	reqID := "get-" + uuid.NewString()
	msg := protocol.DocCollabGetMessage{
		Cmd:       protocol.CmdDocCollabGet,
		RequestID: reqID,
		Path:      path,
	}
	if host != "" {
		msg.Host = protocol.Ptr(host)
	}
	return testworld.Request(app, msg, protocol.EventDocCollabResult, func(r protocol.DocCollabResultMessage) bool {
		return r.RequestID == reqID
	})
}

func setDocCollab(t *testing.T, app *testworld.Peer, path, host string, active bool, collaborators []protocol.SessionID, policy string) protocol.DocCollabResultMessage {
	t.Helper()
	reqID := "collab-" + uuid.NewString()
	msg := protocol.DocCollabSetMessage{
		Cmd:           protocol.CmdDocCollabSet,
		RequestID:     reqID,
		Path:          path,
		Active:        active,
		Collaborators: collaborators,
	}
	if host != "" {
		msg.Host = protocol.Ptr(host)
	}
	if policy != "" {
		msg.Policy = protocol.Ptr(policy)
	}
	return testworld.Request(app, msg, protocol.EventDocCollabResult, func(r protocol.DocCollabResultMessage) bool {
		return r.RequestID == reqID
	})
}

func startDocCollab(t *testing.T, app *testworld.Peer, path, host string, collaborators []protocol.SessionID, policy string) protocol.DocCollabResultMessage {
	t.Helper()
	res := setDocCollab(t, app, path, host, true, collaborators, policy)
	if !res.Ok {
		t.Fatalf("doc_collab_set(%s) failed: %s", path, protocol.Deref(res.Error))
	}
	return res
}

func docThreadAct(t *testing.T, app *testworld.Peer, msg protocol.DocThreadActMessage) protocol.DocThreadActResultMessage {
	t.Helper()
	reqID := "thread-" + uuid.NewString()
	msg.Cmd = protocol.CmdDocThreadAct
	msg.RequestID = reqID
	return testworld.Request(app, msg, protocol.EventDocThreadActResult, func(r protocol.DocThreadActResultMessage) bool {
		return r.RequestID == reqID
	})
}

func TestDocCollabRequiresInviteAndIsolatesProfiles(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	setup := w.TrustedApp()
	profA := createProfile(setup, "Alpha")
	profB := createProfile(setup, "Beta")
	selectProfile(setup, profA.ID)
	appB := w.TrustedApp()
	selectProfile(appB, profB.ID)
	cli := w.Client()

	repo := t.TempDir()
	docPath := filepath.Join(repo, "design.md")
	fsWriteFile(t, docPath, []byte("Alpha draft line.\n"))

	withProfile := func(id string) func(*protocol.SpawnSessionMessage) {
		return func(m *protocol.SpawnSessionMessage) { m.ProfileID = id }
	}
	sessA := protocol.SessionID(w.Spawn(setup, fakeagent.Claude, repo, withProfile(profA.ID)))
	sessOtherA := protocol.SessionID(w.Spawn(setup, fakeagent.Claude, repo, withProfile(profA.ID)))
	sessB := protocol.SessionID(w.Spawn(appB, fakeagent.Claude, repo, withProfile(profB.ID)))

	var dummy map[string]any
	if err := cli.RunCommand("notebook edit", sessA, map[string]any{"path": docPath, "old": "Alpha", "new": "Beta"}, &dummy); err == nil {
		t.Fatalf("expected retired notebook edit command to fail")
	}

	for _, call := range []struct {
		cmd  string
		args map[string]any
	}{
		{"doc edit", map[string]any{"path": docPath, "old": "Alpha", "new": "Beta"}},
		{"doc comment", map[string]any{"path": docPath, "quote": "Alpha", "text": "check"}},
		{"doc reply", map[string]any{"path": docPath, "thread_id": "t-1", "text": "ok"}},
		{"doc threads", map[string]any{"path": docPath}},
	} {
		err := cli.RunCommand(call.cmd, sessA, call.args, &dummy)
		assertRefusalCode(t, err, command.CodeNotCollaborator)
	}

	untrusted := w.App()
	if got := docCollabGet(t, untrusted, " "+docPath, ""); got.Ok {
		t.Fatalf("expected untrusted whitespace-prefixed doc_collab_get refused, got %+v", got)
	}
	if got := setDocCollab(t, untrusted, docPath, "", true, []protocol.SessionID{sessA}, "suggest_all"); got.Ok {
		t.Fatalf("expected untrusted doc_collab_set refused, got %+v", got)
	}
	untrustedSnapReq := "untrusted-open"
	untrustedSnap := testworld.Request(untrusted, protocol.LiveDocOpenMessage{
		Cmd:       protocol.CmdLiveDocOpen,
		Path:      " " + docPath,
		RequestID: protocol.Ptr(untrustedSnapReq),
	}, protocol.EventLiveDocSnapshot, func(m protocol.LiveDocSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == untrustedSnapReq
	})
	if untrustedSnap.Success {
		t.Fatalf("expected untrusted whitespace-prefixed live_doc_open refused, got %+v", untrustedSnap)
	}

	cross := setDocCollab(t, setup, docPath, "", true, []protocol.SessionID{sessB}, "suggest_all")
	if cross.Ok {
		t.Fatalf("expected inviting cross-profile session to be refused")
	}

	startDocCollab(t, setup, docPath, "", []protocol.SessionID{sessA}, "suggest_all")

	if gotB := docCollabGet(t, appB, docPath, ""); !gotB.Ok || (gotB.Collab != nil && gotB.Collab.Active) {
		t.Fatalf("profile B should see inactive collab, got %+v", gotB)
	}
	if takeB := setDocCollab(t, appB, docPath, "", true, []protocol.SessionID{sessB}, "suggest_all"); takeB.Ok {
		t.Fatalf("profile B must not hijack profile A collab: %+v", takeB)
	}
	if endB := setDocCollab(t, appB, docPath, "", false, nil, ""); endB.Ok {
		t.Fatalf("profile B must not end profile A collab: %+v", endB)
	}
	snapBReq := "open-b"
	snapB := testworld.Request(appB, protocol.LiveDocOpenMessage{
		Cmd:       protocol.CmdLiveDocOpen,
		Path:      docPath,
		RequestID: protocol.Ptr(snapBReq),
	}, protocol.EventLiveDocSnapshot, func(m protocol.LiveDocSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == snapBReq
	})
	if snapB.Success {
		t.Fatalf("profile B must not open profile A active collab live doc: %+v", snapB)
	}

	for _, outsider := range []protocol.SessionID{sessOtherA, sessB} {
		assertRefusalCode(t, cli.RunCommand("doc threads", outsider, map[string]any{"path": docPath}, &dummy), command.CodeNotCollaborator)
		assertRefusalCode(t, cli.RunCommand("doc edit", outsider, map[string]any{"path": docPath, "old": "Alpha", "new": "Nope"}, &dummy), command.CodeNotCollaborator)
	}

	endClosed := setDocCollab(t, setup, docPath, "", false, nil, "")
	if !endClosed.Ok {
		t.Fatalf("ending collab on a closed liveDoc failed: %+v", endClosed)
	}
	assertRefusalCode(t, cli.RunCommand("doc threads", sessA, map[string]any{"path": docPath}, &dummy), command.CodeNotCollaborator)
	if after := docCollabGet(t, setup, docPath, ""); !after.Ok || (after.Collab != nil && after.Collab.Active) {
		t.Fatalf("expected closed liveDoc collab persisted inactive, got %+v", after)
	}
}

func TestDocCollabEditPoliciesThreadsDraftPrivacyAndPublish(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.TrustedApp(), w.Client()
	repo := t.TempDir()
	docPath := filepath.Join(repo, "plan.md")
	fsWriteFile(t, docPath, []byte("Keep retry bounded here. Repeat repeat.\n"))
	writer := protocol.SessionID(w.Spawn(app, fakeagent.Claude, repo))
	writerRun := w.Launched(string(writer))

	startDocCollab(t, app, docPath, "", []protocol.SessionID{writer}, "suggest_all")
	if invite := writerRun.Prompted(); !strings.Contains(invite, docPath) || !strings.Contains(invite, "doc_edit") {
		t.Fatalf("unexpected collab invite prompt: %q", invite)
	}
	writerRun.Reply("ready")

	gotCollab := docCollabGet(t, app, docPath, "")
	if !gotCollab.Ok || gotCollab.Collab == nil || !gotCollab.Collab.Active || protocol.Deref(gotCollab.Collab.Policy) != "suggest_all" {
		t.Fatalf("doc_collab_get = %+v, want active suggest_all", gotCollab)
	}

	var suggested protocol.DocEditResult
	if err := cli.RunCommand("doc edit", writer, map[string]any{
		"path": docPath,
		"old":  "bounded",
		"new":  "capped at 30s",
		"note": "Make the timeout concrete.",
	}, &suggested); err != nil {
		t.Fatalf("doc edit suggest_all: %v", err)
	}
	if suggested.Outcome != "suggested" || protocol.Deref(suggested.Suggestion) == "" {
		t.Fatalf("expected suggestion outcome, got %+v", suggested)
	}

	snapReq := "open-abs"
	snap := testworld.Request(app, protocol.LiveDocOpenMessage{
		Cmd:       protocol.CmdLiveDocOpen,
		Path:      docPath,
		RequestID: protocol.Ptr(snapReq),
	}, protocol.EventLiveDocSnapshot, func(m protocol.LiveDocSnapshotMessage) bool {
		return protocol.Deref(m.RequestID) == snapReq
	})
	if !snap.Success || snap.Document == nil || len(snap.Document.Suggestions) != 1 || protocol.Deref(snap.Document.Suggestions[0].Note) != "Make the timeout concrete." {
		t.Fatalf("snapshot missing suggestion note: %+v", snap)
	}
	docID, clientID := protocol.Deref(snap.Doc), protocol.Deref(snap.Client)

	startDocCollab(t, app, docPath, "", []protocol.SessionID{writer}, "apply_all")
	var forced protocol.DocEditResult
	if err := cli.RunCommand("doc edit", writer, map[string]any{
		"path": docPath,
		"old":  "Keep",
		"new":  "Always keep",
		"mode": "suggest",
	}, &forced); err != nil {
		t.Fatalf("doc edit mode=suggest: %v", err)
	}
	if forced.Outcome != "suggested" {
		t.Fatalf("expected forced suggest under apply_all, got %+v", forced)
	}

	var applied protocol.DocEditResult
	if err := cli.RunCommand("doc edit", writer, map[string]any{
		"path": docPath,
		"old":  "here.",
		"new":  "everywhere.",
	}, &applied); err != nil {
		t.Fatalf("doc edit apply_all: %v", err)
	}
	if applied.Outcome != "applied" {
		t.Fatalf("expected applied outcome, got %+v", applied)
	}
	rawDisk, err := os.ReadFile(docPath)
	if err != nil || !strings.Contains(string(rawDisk), "everywhere.") {
		t.Fatalf("expected external repo file updated on disk, got %q err=%v", string(rawDisk), err)
	}

	assertRefusalCode(t, cli.RunCommand("doc edit", writer, map[string]any{
		"path": docPath,
		"old":  "does not exist anywhere",
		"new":  "x",
	}, &suggested), command.CodePassageNotFound)
	assertRefusalCode(t, cli.RunCommand("doc edit", writer, map[string]any{
		"path": docPath,
		"old":  "e",
		"new":  "x",
	}, &suggested), command.CodePassageNotUnique)

	var anchored protocol.DocCommentResult
	if err := cli.RunCommand("doc comment", writer, map[string]any{
		"path":  docPath,
		"quote": "retry bounded",
		"text":  "Should jitter also apply?",
		"kind":  "question",
	}, &anchored); err != nil {
		t.Fatalf("doc comment anchored: %v", err)
	}
	if !anchored.Anchored || anchored.ThreadID == "" {
		t.Fatalf("unexpected anchored comment result: %+v", anchored)
	}
	var overall protocol.DocCommentResult
	if err := cli.RunCommand("doc comment", writer, map[string]any{
		"path": docPath,
		"text": "Strong outline overall.",
	}, &overall); err != nil {
		t.Fatalf("doc comment overall: %v", err)
	}
	if overall.Anchored {
		t.Fatalf("expected overall thread anchored=false, got %+v", overall)
	}

	draftOpen := docThreadAct(t, app, protocol.DocThreadActMessage{
		Doc:     docID,
		Client:  clientID,
		Act:     "open",
		Start:   protocol.Ptr(0),
		End:     protocol.Ptr(4),
		Quote:   protocol.Ptr("Keep"),
		Text:    protocol.Ptr("secret unsent draft"),
		Pending: protocol.Ptr(true),
	})
	if !draftOpen.Ok {
		t.Fatalf("doc_thread_act open failed: %+v", draftOpen)
	}
	draftReply := docThreadAct(t, app, protocol.DocThreadActMessage{
		Doc:      docID,
		Client:   clientID,
		Act:      "reply",
		ThreadID: protocol.Ptr(anchored.ThreadID),
		Text:     protocol.Ptr("secret unsent reply"),
		Pending:  protocol.Ptr(true),
	})
	if !draftReply.Ok {
		t.Fatalf("doc_thread_act reply failed: %+v", draftReply)
	}

	sendNowReply := docThreadAct(t, app, protocol.DocThreadActMessage{
		Doc:      docID,
		Client:   clientID,
		Act:      "reply",
		ThreadID: protocol.Ptr(anchored.ThreadID),
		Text:     protocol.Ptr("immediate reply only"),
		SendNow:  protocol.Ptr(true),
	})
	if !sendNowReply.Ok || protocol.Deref(sendNowReply.Delivered) != 1 {
		t.Fatalf("doc_thread_act send_now reply = %+v, want ok delivered=1", sendNowReply)
	}
	immediatePrompt := writerRun.Prompted()
	if !strings.Contains(immediatePrompt, "immediate reply only") || strings.Contains(immediatePrompt, "secret unsent reply") {
		t.Fatalf("send_now reply prompt leaked queued draft: %q", immediatePrompt)
	}
	writerRun.Reply("noted")

	var listed protocol.DocThreadsResult
	if err := cli.RunCommand("doc threads", writer, map[string]any{"path": docPath}, &listed); err != nil {
		t.Fatalf("doc threads: %v", err)
	}
	if len(listed.Threads) != 2 {
		t.Fatalf("doc threads leaked draft thread: got %+v", listed.Threads)
	}
	for _, th := range listed.Threads {
		for _, m := range th.Messages {
			if strings.Contains(m.Text, "secret unsent") {
				t.Fatalf("doc threads leaked pending message: %+v", m)
			}
		}
	}
	assertRefusalCode(t, cli.RunCommand("doc reply", writer, map[string]any{
		"path":      docPath,
		"thread_id": protocol.Deref(draftOpen.ThreadID),
		"text":      "snooping",
	}, &protocol.DocReplyResult{}), command.CodeThreadNotFound)

	pub := docThreadAct(t, app, protocol.DocThreadActMessage{
		Doc:    docID,
		Client: clientID,
		Act:    "publish",
	})
	if !pub.Ok || protocol.Deref(pub.Delivered) != 1 {
		t.Fatalf("doc_thread_act publish = %+v, want ok delivered=1", pub)
	}
	batchPrompt := writerRun.Prompted()
	for _, want := range []string{"Markdown Annotations", "File: " + docPath, "[" + anchored.ThreadID + "]", "[" + protocol.Deref(draftOpen.ThreadID) + "]", "secret unsent draft", "secret unsent reply"} {
		if !strings.Contains(batchPrompt, want) {
			t.Fatalf("published batch prompt missing %q: %q", want, batchPrompt)
		}
	}
	if err := cli.RunCommand("doc threads", writer, map[string]any{"path": docPath}, &listed); err != nil {
		t.Fatalf("doc threads after publish: %v", err)
	}
	if len(listed.Threads) != 3 {
		t.Fatalf("expected 3 published threads after publish, got %+v", listed.Threads)
	}
	anchoredIdx := slices.IndexFunc(listed.Threads, func(th protocol.LiveDocThread) bool { return th.ID == anchored.ThreadID })
	if anchoredIdx < 0 || !slices.ContainsFunc(listed.Threads[anchoredIdx].Messages, func(m protocol.LiveDocThreadMessage) bool { return m.Text == "secret unsent reply" }) {
		t.Fatalf("expected published draft reply visible in doc threads: %+v", listed.Threads)
	}

	res := docThreadAct(t, app, protocol.DocThreadActMessage{
		Doc:      docID,
		Client:   clientID,
		Act:      "resolve",
		ThreadID: protocol.Ptr(anchored.ThreadID),
		Resolved: protocol.Ptr(true),
	})
	if !res.Ok {
		t.Fatalf("resolve failed: %+v", res)
	}
	if err := cli.RunCommand("doc threads", writer, map[string]any{"path": docPath}, &listed); err != nil {
		t.Fatalf("doc threads open only: %v", err)
	}
	if len(listed.Threads) != 2 {
		t.Fatalf("expected 2 open threads after resolve, got %d", len(listed.Threads))
	}
	if err := cli.RunCommand("doc threads", writer, map[string]any{"path": docPath, "include_resolved": true}, &listed); err != nil {
		t.Fatalf("doc threads include_resolved: %v", err)
	}
	if len(listed.Threads) != 3 {
		t.Fatalf("expected 3 total threads with include_resolved, got %d", len(listed.Threads))
	}

	var agentReply protocol.DocReplyResult
	if err := cli.RunCommand("doc reply", writer, map[string]any{
		"path":      docPath,
		"thread_id": overall.ThreadID,
		"text":      "Thanks!",
		"resolve":   true,
	}, &agentReply); err != nil {
		t.Fatalf("doc reply: %v", err)
	}
	if !agentReply.Resolved || agentReply.MessageID == "" {
		t.Fatalf("unexpected doc reply result: %+v", agentReply)
	}

	end := setDocCollab(t, app, docPath, "", false, nil, "")
	if !end.Ok || protocol.Deref(end.Hash) == "" {
		t.Fatalf("ending collab failed or omitted flushed hash: %+v", end)
	}
	assertRefusalCode(t, cli.RunCommand("doc threads", writer, map[string]any{"path": docPath}, &listed), command.CodeNotCollaborator)
}

func TestDocCollabWorksIdenticallyOnOutpostDocument(t *testing.T) {
	inProcess(t, needsScriptedOutpost)
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", "doc-collab-outpost-token")
	inBubble(t, func(t *testing.T, w *world) {
		farPath := "/remote-only/nonexistent-locally/remote-plan.md"
		farBody := "# Remote Plan\n\nShip v1 today.\n"
		var farMu sync.Mutex
		farVersion := 1
		var reads, writes int
		far := startFarOutpostWith(t, w, nil, bridge.Handlers{daemon.BridgeCall: func(_ *bridge.Conn, incoming ssh.NewChannel) {
			bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
				var head struct {
					Cmd string `json:"cmd"`
				}
				if err := json.Unmarshal(raw, &head); err != nil {
					return nil, err
				}
				farMu.Lock()
				defer farMu.Unlock()
				switch head.Cmd {
				case protocol.CmdTileDocumentRead:
					reads++
					return protocol.TileDocument{
						Content: farBody,
						Hash:    protocol.Ptr(notebook.Hash([]byte(farBody))),
						Version: farVersion,
					}, nil
				case protocol.CmdTileDocumentWrite:
					var req protocol.TileDocumentWriteMessage
					if err := json.Unmarshal(raw, &req); err != nil {
						return nil, err
					}
					if req.Path != farPath {
						t.Errorf("unexpected remote write path %q", req.Path)
					}
					curHash := notebook.Hash([]byte(farBody))
					res := protocol.TileDocumentWriteResultMessage{Event: protocol.EventTileDocumentWriteResult, Success: true}
					if base := protocol.Deref(req.BaseHash); base != "" && base != curHash {
						res.Conflict = protocol.Ptr(true)
						return res, nil
					}
					writes++
					farBody = req.Content
					farVersion++
					res.Hash = protocol.Ptr(notebook.Hash([]byte(farBody)))
					res.Version = protocol.Ptr(farVersion)
					return res, nil
				}
				return struct{}{}, nil
			})
		}})
		outpostAddress := far.network.Addr()
		app, cli := pickerApp(w), w.Client()
		placeSessions(t, w, app, cli, "s1")
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: outpostAddress.String()})
		host := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID

		startDocCollab(t, app, farPath, host, []protocol.SessionID{"s1"}, "apply_all")

		var edited protocol.DocEditResult
		if err := cli.RunCommand("doc edit", "s1", map[string]any{
			"path": farPath,
			"old":  "today.",
			"new":  "cleanly.",
		}, &edited); err != nil {
			t.Fatalf("remote doc edit: %v", err)
		}
		if edited.Outcome != "applied" {
			t.Fatalf("remote doc edit outcome = %+v, want applied", edited)
		}
		farMu.Lock()
		gotBody, gotReads, gotWrites := farBody, reads, writes
		farMu.Unlock()
		if !strings.Contains(gotBody, "Ship v1 cleanly.") || gotReads == 0 || gotWrites != 1 {
			t.Fatalf("remote outpost body=%q reads=%d writes=%d, want Ship v1 cleanly. with bridge reads>0 and writes=1", gotBody, gotReads, gotWrites)
		}

		readsBeforeThreads := gotReads
		var listed protocol.DocThreadsResult
		if err := cli.RunCommand("doc threads", "s1", map[string]any{"path": farPath}, &listed); err != nil {
			t.Fatalf("remote doc threads (closed liveDoc): %v", err)
		}
		farMu.Lock()
		readsAfterThreads := reads
		farMu.Unlock()
		if readsAfterThreads != readsBeforeThreads {
			t.Fatalf("closed-doc doc threads triggered %d unexpected remote reads", readsAfterThreads-readsBeforeThreads)
		}

		var commented protocol.DocCommentResult
		if err := cli.RunCommand("doc comment", "s1", map[string]any{
			"path":  farPath,
			"quote": "Ship v1 cleanly.",
			"text":  "Looks good on the outpost too.",
		}, &commented); err != nil {
			t.Fatalf("remote doc comment: %v", err)
		}
		if !commented.Anchored {
			t.Fatalf("expected remote comment anchored=true")
		}

		snapReq := "open-far-live"
		snap := testworld.Request(app, protocol.LiveDocOpenMessage{
			Cmd:       protocol.CmdLiveDocOpen,
			Host:      protocol.Ptr(host),
			Path:      farPath,
			RequestID: protocol.Ptr(snapReq),
		}, protocol.EventLiveDocSnapshot, func(m protocol.LiveDocSnapshotMessage) bool {
			return protocol.Deref(m.RequestID) == snapReq
		})
		if !snap.Success || snap.Document == nil || !strings.Contains(snap.Document.Text, "Ship v1 cleanly.") || len(snap.Document.Threads) != 1 {
			t.Fatalf("remote live snapshot = %+v, want updated text and 1 thread", snap)
		}
	})
}
