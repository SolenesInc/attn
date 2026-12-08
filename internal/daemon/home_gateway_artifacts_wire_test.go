package daemon_test

import (
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

func TestHomeGatewaySendsAnArtifactInChunksAndTellsOnlyThePhonesHoldingItOpenOfNewVersions(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "artifacts_enabled", "true")
	if err := os.MkdirAll(w.Path("shop"), 0o700); err != nil {
		t.Fatal(err)
	}
	a := artifactWorld{t: t, w: w}
	agent := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(agent)
	page := func(label string) string {
		return "<!doctype html><p>" + label + "</p><!--" + strings.Repeat("board ", 20_000) + "-->"
	}
	publish := func(label string, args map[string]any) protocol.ArtifactPublishResult {
		t.Helper()
		result, err := a.publish(agent, "board.html", page(label), args)
		if err != nil {
			t.Fatal(err)
		}
		return result
	}
	id := publish("version one", map[string]any{"states": "a,b", "width": 1200}).Artifact.ID

	holder := connectPhone(t, w, "holder", app.SelectedProfile())
	holder.welcomed()
	watcher := connectPhone(t, w, "watcher", app.SelectedProfile())
	watcher.welcomed()
	bystander := connectPhone(t, w, "bystander", app.SelectedProfile())
	bystander.welcomed()

	body, first, failed := holder.readArtifact(id, nil)
	if failed != nil {
		t.Fatalf("reading the artifact: %s", failed.Message)
	}
	sum := sha256.Sum256(body)
	if first.Sha256 != hex.EncodeToString(sum[:]) || first.Size != len(body) || len(body) <= 40<<10 || !strings.Contains(string(body), "<p>version one</p>") {
		t.Fatalf("the phone assembled %d bytes with sha256 %x, and the first chunk says %d bytes with sha256 %s; want the published page in more than one chunk", len(body), sum, first.Size, first.Sha256)
	}
	if first.Version != 1 || strings.Join(first.States, ",") != "a,b" || first.Width == nil || *first.Width != 1200 || first.Policy != artifactPolicy {
		t.Fatalf("the first chunk = version %d, states %v, width %v, policy %q; want version 1 with states a,b, width 1200 and the artifact policy", first.Version, first.States, first.Width, first.Policy)
	}

	holder.open(id, 1, false)
	watcher.open(id, 1, false)
	publish("version two", nil)
	holder.changed(id, 2, false)
	watcher.changed(id, 2, false)
	bystander.hearsNoArtifactChange()

	if pinned, chunk, failed := holder.readArtifact(id, protocol.Ptr(1)); failed != nil || chunk.Version != 1 || !strings.Contains(string(pinned), "version one") {
		t.Fatalf("reading version 1 after version 2 = version %d holding %q... (%+v), want version 1", chunk.Version, string(pinned[:min(len(pinned), 40)]), failed)
	}

	holder.send(homegateway.HomeGatewayArtifactClose{Cmd: "artifact_close", ArtifactID: id})
	holder.hearsNoArtifactChange()
	publish("version three", nil)
	watcher.changed(id, 3, false)
	holder.hearsNoArtifactChange()

	stranger := connectPhone(t, w, "stranger", createProfile(app, "Side").ID)
	stranger.welcomed()
	if _, _, failed := stranger.readArtifact(id, nil); failed == nil || failed.Message != "no artifact "+id {
		t.Fatalf("a phone paired to another profile reading the artifact got %+v, want no artifact %s", failed, id)
	}
	stranger.send(homegateway.HomeGatewayArtifactOpen{Cmd: "artifact_open", ArtifactID: id})
	stranger.hearsNoArtifactChange()

	setSetting(t, app, "artifacts_enabled", "false")
	if _, _, failed := watcher.readArtifact(id, nil); failed == nil || !strings.Contains(failed.Message, "artifacts_enabled") {
		t.Fatalf("reading with artifacts off got %+v, want an error naming artifacts_enabled", failed)
	}
	setSetting(t, app, "artifacts_enabled", "true")

	if err := w.Client().RunCommand("artifact withdraw", protocol.SessionID(agent), map[string]any{"artifact": id}, &protocol.ArtifactWithdrawResult{}); err != nil {
		t.Fatal(err)
	}
	watcher.changed(id, 3, true)
	if _, _, failed := watcher.readArtifact(id, nil); failed == nil || !strings.Contains(failed.Message, "withdrawn") {
		t.Fatalf("reading a withdrawn artifact got %+v, want an error saying it was withdrawn", failed)
	}
}

func (p *testPhone) readArtifact(id string, version *int) ([]byte, homegateway.HomeGatewayArtifactChunk, *homegateway.HomeGatewayArtifactError) {
	p.t.Helper()
	var body []byte
	var first homegateway.HomeGatewayArtifactChunk
	for offset := 0; ; {
		requestID := uuid.NewString()
		frame := p.request(homegateway.HomeGatewayArtifactGet{Cmd: "artifact_get", RequestID: requestID, ArtifactID: id, Version: version, Offset: offset}, requestID)
		var chunk homegateway.HomeGatewayArtifactChunk
		if err := json.Unmarshal(frame, &chunk); err != nil {
			p.t.Fatalf("decode %s: %v", frame, err)
		}
		if chunk.Event == "artifact_error" {
			var failed homegateway.HomeGatewayArtifactError
			_ = json.Unmarshal(frame, &failed)
			return nil, first, &failed
		}
		data, err := base64.StdEncoding.DecodeString(chunk.DataBase64)
		if err != nil || chunk.Event != "artifact_chunk" || chunk.Offset != offset || chunk.ArtifactID != id {
			p.t.Fatalf("the home answered %.200s, want the chunk at %d", frame, offset)
		}
		if offset == 0 {
			first = chunk
			version = protocol.Ptr(chunk.Version)
		}
		body = append(body, data...)
		offset += len(data)
		if offset == chunk.Size {
			return body, first, nil
		}
	}
}

func (p *testPhone) open(id string, version int, withdrawn bool) {
	p.t.Helper()
	p.send(homegateway.HomeGatewayArtifactOpen{Cmd: "artifact_open", ArtifactID: id})
	p.changed(id, version, withdrawn)
}

func (p *testPhone) changed(id string, version int, withdrawn bool) {
	p.t.Helper()
	var changed homegateway.HomeGatewayArtifactChanged
	p.next("artifact_changed", &changed)
	if changed.ArtifactID != id || changed.Version != version || protocol.Deref(changed.Withdrawn) != withdrawn {
		p.t.Fatalf("artifact_changed = %+v, want %s at version %d, withdrawn %v", changed, id, version, withdrawn)
	}
}

// hearsNoArtifactChange sends ping and fails on an artifact_changed before the pong. The home handles a phone's
// commands in order, so the pong also proves every command sent before it was handled.
func (p *testPhone) hearsNoArtifactChange() {
	p.t.Helper()
	p.send(homegateway.HomeGatewayPing{Cmd: "ping"})
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		frame := p.receive(guard, "pong")
		var head struct {
			Event string `json:"event"`
		}
		_ = json.Unmarshal(frame, &head)
		switch head.Event {
		case "artifact_changed":
			p.t.Fatalf("the home sent %s to a phone that does not hold the artifact open", frame)
		case "pong":
			return
		}
	}
}
