package daemon_test

import (
	"bufio"
	"bytes"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"os"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

const artifactPolicy = "default-src data: blob: 'unsafe-inline' 'unsafe-eval'; form-action 'none'; base-uri 'none'"

type artifactWorld struct {
	t    *testing.T
	w    *world
	port string
}

func (a artifactWorld) publish(session, file, html string, args map[string]any) (protocol.ArtifactPublishResult, error) {
	path := a.w.Path("shop", file)
	if err := os.WriteFile(path, []byte(html), 0o600); err != nil {
		a.t.Fatal(err)
	}
	if args == nil {
		args = map[string]any{}
	}
	args["path"] = path
	var result protocol.ArtifactPublishResult
	err := a.w.Client().RunCommand("artifact publish", protocol.SessionID(session), args, &result)
	return result, err
}

func (a artifactWorld) get(host, method, path string, header map[string]string) (int, http.Header, string) {
	a.t.Helper()
	req, err := http.NewRequest(method, "http://127.0.0.1:"+a.port+path, nil)
	if err != nil {
		a.t.Fatal(err)
	}
	req.Host = host + ":" + a.port
	for key, value := range header {
		req.Header.Set(key, value)
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		a.t.Fatal(err)
	}
	defer resp.Body.Close()
	body, _ := io.ReadAll(resp.Body)
	return resp.StatusCode, resp.Header, string(body)
}

func hostOf(id string) string { return id + ".localhost" }

func pageOf(id string) string { return "attn." + hostOf(id) }

func (a artifactWorld) pageComment(host, origin string, comments []protocol.ArtifactComment) *http.Request {
	a.t.Helper()
	batch, err := json.Marshal(map[string]any{"window": protocol.ArtifactWindow{Width: 1100, Height: 813}, "comments": comments})
	if err != nil {
		a.t.Fatal(err)
	}
	req, err := http.NewRequest(http.MethodPost, "http://127.0.0.1:"+a.port+"/comment", bytes.NewReader(batch))
	if err != nil {
		a.t.Fatal(err)
	}
	req.Host = host + ":" + a.port
	req.Header.Set("Content-Type", "application/json")
	if origin != "" {
		req.Header.Set("Origin", "http://"+origin+":"+a.port)
	}
	return req
}

func (a artifactWorld) commentFromPage(host, origin string, comments []protocol.ArtifactComment) (int, string) {
	a.t.Helper()
	resp, err := http.DefaultClient.Do(a.pageComment(host, origin, comments))
	if err != nil {
		a.t.Fatal(err)
	}
	defer resp.Body.Close()
	body, _ := io.ReadAll(resp.Body)
	return resp.StatusCode, strings.TrimSpace(string(body))
}

// commentAndLeave sends the comments as a page whose tab closes while the daemon takes them: once it asked for the body
// and before it answers.
func (a artifactWorld) commentAndLeave(page string, comments []protocol.ArtifactComment) {
	a.t.Helper()
	req := a.pageComment(page, page, comments)
	req.Header.Set("Expect", "100-continue")
	var sent bytes.Buffer
	if err := req.Write(&sent); err != nil {
		a.t.Fatal(err)
	}
	head, batch, _ := bytes.Cut(sent.Bytes(), []byte("\r\n\r\n"))
	conn, err := net.Dial("tcp", "127.0.0.1:"+a.port)
	if err != nil {
		a.t.Fatal(err)
	}
	defer conn.Close()
	if _, err := conn.Write(append(head, "\r\n\r\n"...)); err != nil {
		a.t.Fatal(err)
	}
	if resp, err := http.ReadResponse(bufio.NewReader(conn), req); err != nil || resp.StatusCode != http.StatusContinue {
		a.t.Fatalf("a comment that waits to send its body was answered %+v, %v, want 100", resp, err)
	}
	if _, err := conn.Write(batch); err != nil {
		a.t.Fatal(err)
	}
}

func TestAPublishedArtifactIsServedAloneAndReachesNothingElse(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	_, port, err := net.SplitHostPort(w.WSAddr)
	if err != nil {
		t.Fatal(err)
	}
	a := artifactWorld{t: t, w: w, port: port}
	if err := os.MkdirAll(w.Path("shop"), 0o700); err != nil {
		t.Fatal(err)
	}
	agent := w.Spawn(app, shellHarness, w.Path("shop"))

	setSetting(t, app, "artifacts_enabled", "false")
	if _, err := a.publish(agent, "off.html", "<p>off</p>", nil); err == nil || !strings.Contains(err.Error(), "artifacts_enabled") {
		t.Fatalf("publish with artifacts off answered %v, want a refusal naming artifacts_enabled", err)
	}
	setSetting(t, app, "artifacts_enabled", "true")

	launcher, err := a.publish(agent, "launcher.html", "<!doctype html><p>launcher v1</p>", map[string]any{"states": "a,#b"})
	if err != nil {
		t.Fatal(err)
	}
	other, err := a.publish(agent, "other.html", "<!doctype html><p>other</p>", nil)
	if err != nil {
		t.Fatal(err)
	}
	if launcher.Artifact.Name != "launcher" || launcher.Artifact.Version != 1 || launcher.Artifact.Address != "attn://artifact/"+launcher.Artifact.ID || strings.Join(launcher.Artifact.States, ",") != "a,b" {
		t.Fatalf("first publish answered %+v, want launcher version 1 at its attn://artifact address with states a,b", launcher.Artifact)
	}

	open := openArtifactStream(t, w, launcher.Artifact.ID)
	open.awaitEvent("name", "launcher")
	open.awaitEvent("version", "1")

	t.Run("the publish names where to look at it and states the page never reads", func(t *testing.T) {
		if launcher.URL != "http://"+hostOf(launcher.Artifact.ID)+":"+port+"/" {
			t.Fatalf("publish answered url %v, want http://%s:%s/", launcher.URL, hostOf(launcher.Artifact.ID), port)
		}
		if len(launcher.Warnings) != 1 || !strings.Contains(launcher.Warnings[0], "never reads location.hash") {
			t.Fatalf("states for a page that never reads location.hash answered warnings %q, want one naming location.hash", launcher.Warnings)
		}
		reads, err := a.publish(agent, "reads.html", "<!doctype html><script>document.title = location.hash</script>", map[string]any{"states": "a,b"})
		if err != nil {
			t.Fatal(err)
		}
		if len(reads.Warnings) != 0 {
			t.Fatalf("states for a page that reads location.hash answered warnings %q, want none", reads.Warnings)
		}
		var withdrawn protocol.ArtifactWithdrawResult
		if err := w.Client().RunCommand("artifact withdraw", protocol.SessionID(agent), map[string]any{"artifact": "reads"}, &withdrawn); err != nil {
			t.Fatal(err)
		}
	})

	t.Run("the same bytes add no version", func(t *testing.T) {
		again, err := a.publish(agent, "launcher.html", "<!doctype html><p>launcher v1</p>", nil)
		if err != nil {
			t.Fatal(err)
		}
		var shown protocol.ArtifactShowResult
		if err := w.Client().RunCommand("artifact show", protocol.SessionID(agent), map[string]any{"artifact": "launcher"}, &shown); err != nil {
			t.Fatal(err)
		}
		if !again.Unchanged || again.Artifact.ID != launcher.Artifact.ID || len(shown.Versions) != 1 {
			t.Fatalf("a second publish of the same bytes answered %+v and left %d versions, want unchanged and 1", again, len(shown.Versions))
		}
	})

	t.Run("new bytes add a version that keeps the states, and every version stays served", func(t *testing.T) {
		replaced, err := a.publish(agent, "launcher.html", "<!doctype html><p>launcher v2</p>", nil)
		if err != nil {
			t.Fatal(err)
		}
		if replaced.Unchanged || replaced.Artifact.ID != launcher.Artifact.ID || replaced.Artifact.Version != 2 || strings.Join(replaced.Artifact.States, ",") != "a,b" {
			t.Fatalf("a publish of new bytes answered %+v, want version 2 of the same artifact with states a,b", replaced)
		}
		open.awaitEvent("version", "2")
		for path, want := range map[string]string{"/": "launcher v2", "/v/1": "launcher v1", "/v/2": "launcher v2"} {
			status, header, body := a.get(hostOf(launcher.Artifact.ID), http.MethodGet, path, nil)
			if status != http.StatusOK || !strings.Contains(body, want) || header.Get("Content-Security-Policy") != artifactPolicy {
				t.Errorf("GET %s answered %d %q with policy %q, want %q under the artifact policy", path, status, body, header.Get("Content-Security-Policy"), want)
			}
		}
	})

	t.Run("its address serves nothing of the daemon", func(t *testing.T) {
		host := hostOf(launcher.Artifact.ID)
		for _, path := range []string{"/ws", "/mcp", "/v1/mcp", "/health", "/agents", "/v/3", "/../" + other.Artifact.ID} {
			if status, _, body := a.get(host, http.MethodGet, path, nil); status == http.StatusOK || status == http.StatusSwitchingProtocols || strings.Contains(body, "other") {
				t.Errorf("GET %s on the artifact's address answered %d %q, want a refusal", path, status, body)
			}
		}
		for _, path := range []string{"/mcp", "/v1/mcp"} {
			if status, _, _ := a.get(host, http.MethodPost, path, nil); status != http.StatusMethodNotAllowed {
				t.Errorf("POST %s on the artifact's address answered %d, want 405", path, status)
			}
		}
		if status, _, _ := a.get(host, http.MethodGet, "/favicon.ico", nil); status != http.StatusNoContent {
			t.Errorf("GET /favicon.ico answered %d, want 204", status)
		}
	})

	t.Run("its page for the browser frames only the artifact and serves nothing of the daemon", func(t *testing.T) {
		host, page := hostOf(launcher.Artifact.ID), pageOf(launcher.Artifact.ID)
		status, header, body := a.get(page, http.MethodGet, "/", nil)
		policy := header.Get("Content-Security-Policy")
		if status != http.StatusOK || !strings.Contains(body, "launcher") || !strings.Contains(policy, "frame-src http://"+host+":"+port+";") || !strings.Contains(policy, "frame-ancestors 'none'") || !strings.Contains(policy, "default-src 'none'") {
			t.Fatalf("the page answered %d %q with policy %q, want launcher's page framing only http://%s:%s", status, body, policy, host, port)
		}
		status, header, body = a.get(host, http.MethodGet, "/pick/1", nil)
		if status != http.StatusOK || !strings.HasPrefix(body, "<!doctype html><script>") || !strings.HasSuffix(body, "</script><p>launcher v1</p>") || header.Get("Content-Security-Policy") != artifactPolicy {
			t.Fatalf("GET /pick/1 answered %d %q with policy %q, want version 1 with the pick layer after its doctype under the artifact policy", status, body, header.Get("Content-Security-Policy"))
		}
		for _, path := range []string{"/ws", "/mcp", "/v1/mcp", "/health", "/agents", "/v/1", "/pick/1"} {
			if status, _, body := a.get(page, http.MethodGet, path, nil); status == http.StatusOK || status == http.StatusSwitchingProtocols || strings.Contains(body, "launcher v") {
				t.Errorf("GET %s on the page's address answered %d %q, want a refusal", path, status, body)
			}
		}
		for _, path := range []string{"/mcp", "/v1/mcp"} {
			if status, _, _ := a.get(page, http.MethodPost, path, nil); status != http.StatusMethodNotAllowed {
				t.Errorf("POST %s on the page's address answered %d, want 405", path, status)
			}
		}
		if status, _ := a.commentFromPage(host, page, launcherComments[:1]); status != http.StatusMethodNotAllowed {
			t.Errorf("POST /comment on the artifact's own address answered %d, want 405", status)
		}
	})

	t.Run("the daemon refuses the artifact's origin", func(t *testing.T) {
		status, _, _ := a.get("127.0.0.1", http.MethodGet, "/ws", map[string]string{
			"Origin": "http://" + hostOf(launcher.Artifact.ID) + ":" + port, "Connection": "Upgrade", "Upgrade": "websocket",
			"Sec-WebSocket-Version": "13", "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ==",
		})
		if status != http.StatusForbidden {
			t.Fatalf("/ws with the artifact's Origin answered %d, want 403", status)
		}
	})

	t.Run("each artifact has its own origin and serves only its own bytes", func(t *testing.T) {
		_, _, mine := a.get(hostOf(other.Artifact.ID), http.MethodGet, "/", nil)
		_, _, theirs := a.get(hostOf(other.Artifact.ID), http.MethodGet, "/v/2", nil)
		if !strings.Contains(mine, "other") || strings.Contains(theirs, "launcher") {
			t.Fatalf("the other artifact's address served %q and %q, want only its own bytes", mine, theirs)
		}
	})

	t.Run("an artifact over the limit is refused and changes nothing", func(t *testing.T) {
		huge := "<!doctype html><p>" + strings.Repeat("x", 12<<20) + "</p>"
		if _, err := a.publish(agent, "launcher.html", huge, nil); err == nil || !strings.Contains(err.Error(), "max_artifact_bytes") {
			t.Fatalf("a 12 MiB publish answered %v, want a refusal naming max_artifact_bytes", err)
		}
		_, _, body := a.get(hostOf(launcher.Artifact.ID), http.MethodGet, "/", nil)
		if !strings.Contains(body, "launcher v2") {
			t.Fatalf("after a refused publish the artifact serves %q, want version 2", body)
		}
	})

	t.Run("an app on another profile finds no artifact to comment on", func(t *testing.T) {
		side := w.AppOn(string(createProfile(app, "Side").ID))
		if result := commentFromApp(side, launcher.Artifact.ID, launcherComments); result.Success || protocol.Deref(result.Error) != "no artifact "+launcher.Artifact.ID {
			t.Fatalf("an app on another profile commenting answered %+v, want no artifact %s", result, launcher.Artifact.ID)
		}
	})

	t.Run("names are unique within an owner, and only the publisher withdraws", func(t *testing.T) {
		neighbor := w.Spawn(app, shellHarness, w.Path("shop"))
		theirs, err := a.publish(neighbor, "launcher.html", "<!doctype html><p>their launcher</p>", nil)
		if err != nil {
			t.Fatal(err)
		}
		if theirs.Artifact.ID == launcher.Artifact.ID || theirs.Artifact.Version != 1 {
			t.Fatalf("another session's launcher answered %+v, want an artifact of its own", theirs.Artifact)
		}
		if _, _, body := a.get(hostOf(launcher.Artifact.ID), http.MethodGet, "/", nil); !strings.Contains(body, "launcher v2") {
			t.Fatalf("after another session published its launcher, ours serves %q, want version 2", body)
		}
		var refused protocol.ArtifactWithdrawResult
		if err := w.Client().RunCommand("artifact withdraw", protocol.SessionID(neighbor), map[string]any{"artifact": launcher.Artifact.ID}, &refused); err == nil || !strings.Contains(err.Error(), "not yours") {
			t.Fatalf("another session withdrawing our launcher answered %v, want a refusal", err)
		}
	})

	t.Run("states given with unchanged bytes are named as not applied", func(t *testing.T) {
		again, err := a.publish(agent, "launcher.html", "<!doctype html><p>launcher v2</p>", map[string]any{"states": "c"})
		if err != nil {
			t.Fatal(err)
		}
		if !again.Unchanged || strings.Join(again.Artifact.States, ",") != "a,b" || !strings.Contains(strings.Join(again.Warnings, "\n"), "stay as they were") {
			t.Fatalf("unchanged bytes with new states answered %+v, want unchanged, states a,b and a warning that they stay", again)
		}
	})

	t.Run("a withdrawn artifact is gone", func(t *testing.T) {
		var withdrawn protocol.ArtifactWithdrawResult
		if err := w.Client().RunCommand("artifact withdraw", protocol.SessionID(agent), map[string]any{"artifact": "launcher"}, &withdrawn); err != nil {
			t.Fatal(err)
		}
		open.awaitEvent("withdrawn", "2")
		if status, _, _ := a.get(hostOf(launcher.Artifact.ID), http.MethodGet, "/v/1", nil); status != http.StatusGone {
			t.Fatalf("a withdrawn artifact answered %d, want 410", status)
		}
		if status, _, _ := a.get(pageOf(launcher.Artifact.ID), http.MethodGet, "/", nil); status != http.StatusGone {
			t.Fatalf("a withdrawn artifact's page answered %d, want 410", status)
		}
		var listed protocol.ArtifactListResult
		if err := w.Client().RunCommand("artifact list", protocol.SessionID(agent), map[string]any{}, &listed); err != nil {
			t.Fatal(err)
		}
		if len(listed.Artifacts) != 2 || listed.Artifacts[0].ID == launcher.Artifact.ID || listed.Artifacts[1].ID == launcher.Artifact.ID {
			t.Fatalf("artifact list shows %+v, want the neighbor's launcher and other", listed.Artifacts)
		}
		var listedByUser protocol.ArtifactListResult
		if err := w.Client().RunCommand("artifact list", "", map[string]any{}, &listedByUser); err != nil {
			t.Fatal(err)
		}
		if len(listedByUser.Artifacts) != len(listed.Artifacts) {
			t.Fatalf("artifact list run by the user outside a session shows %+v, want the profile's %d", listedByUser.Artifacts, len(listed.Artifacts))
		}
		setSetting(t, app, "artifacts_enabled", "false")
		if err := w.Client().RunCommand("artifact withdraw", protocol.SessionID(agent), map[string]any{"artifact": "other"}, &withdrawn); err != nil {
			t.Fatalf("withdraw with artifacts off answered %v, want the way out to stay open", err)
		}
	})
}
