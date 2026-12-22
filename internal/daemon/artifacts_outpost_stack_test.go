package daemon_test

import (
	"bufio"
	"bytes"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func awaitOutpostInSync(app *testworld.Peer, host string) {
	app.T.Helper()
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.ContainsFunc(m.Outposts, func(row protocol.OutpostInfo) bool {
			return row.ID == host && row.State == protocol.OutpostStateConnected && row.Notebook != nil && row.Notebook.State == protocol.OutpostNotebookStateInSync
		})
	})
}

func TestAnArtifactPublishedOnAnOutpostIsKeptAtTheHomeAndServedOnTheOutpostWithItsNewVersionsAndTakesCommentsThere(t *testing.T) {
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	app := pair.App
	awaitOutpostInSync(app, pair.Host)
	agent := home.Spawn(app, fakeagent.Claude, outpost.Path("shop"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	run := outpost.LaunchedCarrying(app.Terminal(agent))

	page := outpost.Path("shop", "launcher.html")
	publish := func(html string) protocol.ArtifactPublishResult {
		t.Helper()
		if err := os.WriteFile(page, []byte(html), 0o600); err != nil {
			t.Fatal(err)
		}
		var result protocol.ArtifactPublishResult
		if err := outpost.Client().RunCommand("artifact publish", protocol.SessionID(agent), map[string]any{"path": page}, &result); err != nil {
			t.Fatal(err)
		}
		return result
	}
	first := publish("<!doctype html><p>launcher v1</p>")
	_, port, err := net.SplitHostPort(outpost.WSAddr)
	if err != nil {
		t.Fatal(err)
	}
	request := func(path string) *http.Response {
		t.Helper()
		req, err := http.NewRequest(http.MethodGet, "http://127.0.0.1:"+port+path, nil)
		if err != nil {
			t.Fatal(err)
		}
		req.Host = first.Artifact.ID + ".localhost:" + port
		resp, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		return resp
	}

	served := request("/")
	body, _ := io.ReadAll(served.Body)
	served.Body.Close()
	if served.StatusCode != http.StatusOK || !strings.Contains(string(body), "launcher v1") || served.Header.Get("Content-Security-Policy") != artifactPolicy {
		t.Fatalf("the outpost served the artifact as %d %q with policy %q, want version 1 under the artifact policy", served.StatusCode, body, served.Header.Get("Content-Security-Policy"))
	}
	var listed protocol.ArtifactListResult
	if err := home.Client().RunCommand("artifact list", protocol.SessionID(agent), map[string]any{}, &listed); err != nil {
		t.Fatal(err)
	}
	if len(listed.Artifacts) != 1 || listed.Artifacts[0].ID != first.Artifact.ID {
		t.Fatalf("the home lists %+v, want the artifact published on the outpost", listed.Artifacts)
	}
	if _, err := os.Stat(filepath.Join(home.Dir, "artifacts", first.Artifact.ID)); err != nil {
		t.Fatalf("the home keeps no bytes of the artifact: %v", err)
	}
	if _, err := os.Stat(filepath.Join(outpost.Dir, "artifacts")); err == nil {
		t.Fatal("the outpost kept a copy of the artifact; the home keeps it")
	}

	events := request("/events")
	defer events.Body.Close()
	lines := bufio.NewReader(events.Body)
	nextVersion := func() string {
		t.Helper()
		event := ""
		for {
			line, err := lines.ReadString('\n')
			if err != nil {
				t.Fatalf("the event stream ended: %v", err)
			}
			if name, ok := strings.CutPrefix(line, "event: "); ok {
				event = strings.TrimSpace(name)
			}
			if data, ok := strings.CutPrefix(line, "data: "); ok && event == "version" {
				return strings.TrimSpace(data)
			}
		}
	}
	if opened := nextVersion(); opened != "1" {
		t.Fatalf("the event stream opened on version %s, want 1", opened)
	}
	second := publish("<!doctype html><p>launcher v2</p>")
	if second.Artifact.Version != 2 {
		t.Fatalf("the second publish answered version %d, want 2", second.Artifact.Version)
	}
	if next := nextVersion(); next != "2" {
		t.Fatalf("the event stream on the outpost announced version %s, want 2", next)
	}

	pageHost := "attn." + first.Artifact.ID + ".localhost:" + port
	fromPage := func(method, path string, body io.Reader) *http.Response {
		t.Helper()
		req, err := http.NewRequest(method, "http://127.0.0.1:"+port+path, body)
		if err != nil {
			t.Fatal(err)
		}
		req.Host = pageHost
		req.Header.Set("Origin", "http://"+pageHost)
		resp, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		resp.Body.Close()
		return resp
	}
	if framing := fromPage(http.MethodGet, "/", nil); framing.StatusCode != http.StatusOK || !strings.Contains(framing.Header.Get("Content-Security-Policy"), "frame-src http://"+first.Artifact.ID+".localhost:"+port+";") {
		t.Fatalf("the outpost served the artifact's page as %d with policy %q, want it framing the artifact at the outpost's address", framing.StatusCode, framing.Header.Get("Content-Security-Policy"))
	}
	batch, err := json.Marshal(map[string]any{"window": protocol.ArtifactWindow{Width: 1100, Height: 813}, "comments": launcherComments})
	if err != nil {
		t.Fatal(err)
	}
	if sent := fromPage(http.MethodPost, "/comment", bytes.NewReader(batch)); sent.StatusCode != http.StatusNoContent {
		t.Fatalf("commenting from the artifact's page on the outpost answered %d, want it sent", sent.StatusCode)
	}
	if got := run.Prompted(); got != launcherCommentsMessage {
		t.Fatalf("the publisher on the outpost was typed\n%s\nwant the message the app sends\n%s", got, launcherCommentsMessage)
	}
}
