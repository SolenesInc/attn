package main

import (
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

type releaseSource struct {
	url     string
	lookups atomic.Int32
	latest  atomic.Value
}

func serveLatestRelease(t *testing.T, version string) *releaseSource {
	t.Helper()
	source := &releaseSource{}
	source.publish(version)
	mux := http.NewServeMux()
	mux.HandleFunc("/releases/latest", func(w http.ResponseWriter, r *http.Request) {
		source.lookups.Add(1)
		http.Redirect(w, r, "/releases/tag/v"+source.latest.Load().(string), http.StatusFound)
	})
	mux.HandleFunc("/releases/tag/", func(w http.ResponseWriter, r *http.Request) {})
	server := httptest.NewServer(mux)
	t.Cleanup(server.Close)
	source.url = server.URL + "/releases/download"
	return source
}

func (s *releaseSource) publish(version string) {
	s.latest.Store(version)
}

func awaitSetting(app *testworld.Peer, key string) any {
	if value := app.Initial.Settings[key]; value != nil && value != "" {
		return value
	}
	update := testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return m.Settings[key] != nil && m.Settings[key] != ""
	})
	return update.Settings[key]
}

func updateStatus(t *testing.T, stack *testworld.Stack) protocol.UpdateStatus {
	t.Helper()
	result := stack.Attn("update", "status", "--json")
	if result.Code != 0 {
		t.Fatalf("attn update status: %+v", result)
	}
	t.Log(result.Stdout)
	var status protocol.UpdateStatus
	result.JSON(t, &status)
	return status
}

func inMacAppBundle(t *testing.T, binary string) string {
	t.Helper()
	dir := filepath.Join(t.TempDir(), "attn.app", "Contents", "MacOS")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"attn", "attnd"} {
		bytes, err := os.ReadFile(filepath.Join(filepath.Dir(binary), name))
		if err != nil {
			t.Fatal(err)
		}
		if err := fakeagent.WriteExecutable(filepath.Join(dir, name), bytes, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	return filepath.Join(dir, "attn")
}

func TestUpdateStatusNamesEachInstallKind(t *testing.T) {
	release := testworld.AttnUpdateBinary(t, "1.0.0", "release", serveLatestRelease(t, "1.0.0").url)
	source := testworld.AttnUpdateBinary(t, "1.0.0", "source", "")
	unknown := testworld.AttnUpdateBinary(t, "1.0.0", "unknown", "")
	for _, install := range []struct {
		kind, binary, instance string
	}{
		{"release_app", inMacAppBundle(t, release), ""},
		{"release_binary", release, ""},
		{"source", source, ""},
		{"named_instance", source, "updatetest"},
		{"unknown", unknown, ""},
	} {
		t.Run(install.kind, func(t *testing.T) {
			stack := testworld.NewStack(t, testworld.WithoutAgentKit())
			stack.RunFrom(install.binary)
			if install.instance != "" {
				stack.Vars = append(stack.Vars, "ATTN_INSTANCE="+install.instance)
			}
			stack.Start()
			status := updateStatus(t, stack)
			if status.Kind != install.kind || status.Version != "1.0.0" {
				t.Fatalf("status = %+v, want kind %s at 1.0.0", status, install.kind)
			}
			if install.kind == "unknown" {
				refusal := protocol.Deref(status.Refusal)
				if !strings.Contains(refusal, `"unknown"`) || !strings.Contains(refusal, "make install") {
					t.Fatalf("refusal = %q, want the channel and make install", refusal)
				}
			}
		})
	}
}

func TestUpdateStatusOnAnOutpostAnswersFromTheHome(t *testing.T) {
	home, outpost := testworld.NewStack(t, testworld.WithoutAgentKit()), testworld.NewStack(t, testworld.WithoutAgentKit())
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	result := outpost.Attn("update", "status", "--json")
	if result.Code != 0 {
		t.Fatalf("attn update status on the outpost: %+v", result)
	}
	t.Log(result.Stdout)
	var status protocol.UpdateStatus
	result.JSON(t, &status)
	if status.Kind != "outpost" || protocol.Deref(status.Outpost) != "outpost" || protocol.Deref(status.HomeKind) != "unknown" {
		t.Fatalf("status from the outpost = %+v", status)
	}
}

func TestAPublishedReleaseReachesTheCLIAndTheApp(t *testing.T) {
	source := serveLatestRelease(t, "99.0.0")
	stack := testworld.NewStack(t, testworld.WithoutAgentKit())
	stack.RunFrom(testworld.AttnUpdateBinary(t, "1.0.0", "release", source.url))
	stack.Start()
	app := stack.App()
	if version := awaitSetting(app, setting.UpdateAvailableVersion.Key); version != "99.0.0" {
		t.Fatalf("the app's available version = %q", version)
	}
	status := updateStatus(t, stack)
	if protocol.Deref(status.AvailableVersion) != "99.0.0" || !strings.HasSuffix(protocol.Deref(status.AvailableURL), "/releases/tag/v99.0.0") {
		t.Fatalf("status = %+v", status)
	}
	if source.lookups.Load() == 0 {
		t.Fatal("the daemon never asked its release source")
	}
}

func TestASourceInstallNeverAsksForReleases(t *testing.T) {
	source := serveLatestRelease(t, "99.0.0")
	stack := testworld.NewStack(t, testworld.WithoutAgentKit())
	stack.RunFrom(testworld.AttnUpdateBinary(t, "1.0.0", "source", source.url))
	stack.Start()
	status := updateStatus(t, stack)
	if status.AvailableVersion != nil || status.CheckedAt != nil || source.lookups.Load() != 0 {
		t.Fatalf("a source install looked for releases: %+v, lookups %d", status, source.lookups.Load())
	}
	if status.Commit == "" {
		t.Fatalf("status names no installed commit: %+v", status)
	}
	if offers := releaseOffers(stack.App()); len(offers) != 0 {
		t.Fatalf("a source install offered a release: %+v", offers)
	}
}

func releaseOffers(app *testworld.Peer) []protocol.Notification {
	mark := len(app.Log())
	app.Send(protocol.NotificationListMessage{Cmd: protocol.CmdNotificationList, RequestID: protocol.Ptr("release-offers")})
	result := testworld.AwaitSince(app, mark, protocol.EventNotificationListResult, func(protocol.NotificationListResultMessage) bool { return true })
	var offers []protocol.Notification
	for _, n := range result.Notifications {
		if n.Kind == "update_available" {
			offers = append(offers, n)
		}
	}
	return offers
}

func awaitReleaseCheck(stack *testworld.Stack) {
	stack.AwaitTimer(daemon.ReleaseCheckTimer)
}

func checkReleasesAgain(stack *testworld.Stack) {
	stack.FirePending(daemon.ReleaseCheckTimer)
	awaitReleaseCheck(stack)
}

func requireOffers(t *testing.T, app *testworld.Peer, want ...string) []protocol.Notification {
	t.Helper()
	offers := releaseOffers(app)
	var got []string
	for _, n := range offers {
		state := "open"
		if n.ReadAt != "" {
			state = "read"
		}
		if len(n.Actions) == 0 {
			state = "resolved"
		}
		got = append(got, n.SourceID+" "+state)
	}
	if strings.Join(got, ", ") != strings.Join(want, ", ") {
		t.Fatalf("release offers = %v, want %v: %+v", got, want, offers)
	}
	return offers
}

func TestEachNewerReleaseIsOfferedOnceInEveryProfileUntilTheBuildReachesIt(t *testing.T) {
	source := serveLatestRelease(t, "2.0.0")
	stack := testworld.NewStack(t, testworld.WithoutAgentKit())
	stack.RunFrom(testworld.AttnUpdateBinary(t, "1.0.0", "release", source.url))
	stack.Start()
	awaitReleaseCheck(stack)
	app := stack.App()
	created := testworld.Request(app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "side", Name: "Side"},
		protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "side" })
	if !created.Success {
		t.Fatalf("create Side: %+v", created)
	}
	side := stack.AppOn(created.Profile.ID)

	for _, peer := range []*testworld.Peer{app, side} {
		offer := requireOffers(t, peer, "2.0.0 open")[0]
		if offer.Title != "attn 2.0.0 is available" || len(offer.Actions) != 1 || offer.Actions[0].Kind != "start_update" || offer.Actions[0].Label != "Update" {
			t.Fatalf("the offer = %+v", offer)
		}
		t.Logf("offered: %+v", offer)
	}

	read := testworld.Request(app, protocol.NotificationMarkReadMessage{Cmd: protocol.CmdNotificationMarkRead, RequestID: protocol.Ptr("read"), NotificationID: protocol.Ptr("update_available:2.0.0")},
		protocol.EventNotificationMarkReadResult, func(r protocol.NotificationMarkReadResultMessage) bool { return r.RequestID == "read" })
	if !read.Success {
		t.Fatalf("mark the offer read: %+v", read)
	}
	checkReleasesAgain(stack)
	if offer := requireOffers(t, app, "2.0.0 read")[0]; len(offer.Actions) != 1 {
		t.Fatalf("a second check changed the read offer: %+v", offer)
	}

	source.publish("3.0.0")
	checkReleasesAgain(stack)
	requireOffers(t, app, "3.0.0 open", "2.0.0 resolved")
	requireOffers(t, side, "3.0.0 open", "2.0.0 resolved")

	stack.Stop()
	stack.RunFrom(testworld.AttnUpdateBinary(t, "3.0.0", "release", source.url))
	stack.Start()
	awaitReleaseCheck(stack)
	requireOffers(t, stack.App(), "3.0.0 resolved", "2.0.0 resolved")
}
