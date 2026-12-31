package daemon_test

import (
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	uploadInterval     = 5 * time.Minute
	minuteLimitRefusal = `{"limit":"events_per_install_per_minute","value":10000,"observed":10200,"retry_after_s":600}`
)

func inWorldUploadingTo(t *testing.T, link *testworld.IngestLink, script func(t *testing.T, w *world)) {
	t.Helper()
	prepared := prepareWorld(t)
	t.Setenv(config.AnalyticsIngestURLEnv, link.URL)
	inPreparedWorld(t, prepared, script)
}

func TestSharingUploadsTheOutboxToAttnIngestUntilTheUserForgetsTheInstall(t *testing.T) {
	startsIn2000(t)
	clickHouse := testworld.NewClickHouse(t)
	ingest := testworld.StartIngest(t, clickHouse)
	link := ingest.Link(t)
	inWorldUploadingTo(t, link, func(t *testing.T, w *world) {
		app := w.App()
		setSetting(t, app, "analytics.enabled", "true")
		setSetting(t, app, "analytics.share_vents", "true")
		setSetting(t, app, "analytics.sharing_enabled", "true")
		w.advance(0)
		const ventText = "attn seed tend refused a seed held by a session that ended."
		vent := recordInjectedVent(t, w, ventText)
		if vent.Send == nil || *vent.Send != protocol.VentSendQueued {
			t.Fatalf("with sharing and Send vents on a new vent's send state is %v, want queued", vent.Send)
		}
		w.advance(uploadInterval)
		testworld.Await(app, protocol.EventVentsUpdated, func(m protocol.VentsUpdatedMessage) bool {
			return len(m.Vents) == 1 && m.Vents[0].Send != nil && *m.Vents[0].Send == protocol.VentSendSent
		})
		status := analyticsStatus(app)
		if status.LastSentAt == nil || status.LastRefusal != nil {
			t.Fatalf("after an accepted upload the status is last_sent_at %v, last_refusal %q", status.LastSentAt, protocol.Deref(status.LastRefusal))
		}
		assertServerHoldsWhatWasSent(t, clickHouseEvents(t, clickHouse), status)
		build := analytics.CurrentBuild()
		if got, want := clickHouse.Query(t, "SELECT DISTINCT build_protocol, build_os, build_arch, app_version, app_channel FROM events"),
			strings.Join([]string{build.Protocol, build.Os, build.Arch, testworld.AppVersion, testworld.AppChannel}, "\t"); got != want {
			t.Fatalf("stored build block %q, want %q", got, want)
		}
		var props map[string]any
		if err := json.Unmarshal([]byte(clickHouse.Query(t, "SELECT props FROM events WHERE stream = 'vent'")), &props); err != nil {
			t.Fatalf("the vent row: %v", err)
		}
		if props["text"] != ventText || props["harness"] != "claude" {
			t.Errorf("the vent row's props %v lack its text or harness", props)
		}
		for _, private := range []string{"session_label", "seed_id", "transcript"} {
			if _, ok := props[private]; ok {
				t.Errorf("the vent row carries %s: %v", private, props)
			}
		}

		if kept := setVentSend(app, vent.ID, false); kept.Success || !strings.Contains(protocol.Deref(kept.Error), "already sent") {
			t.Fatalf("keeping a sent vent = success %v, error %q; want refused as already sent", kept.Success, protocol.Deref(kept.Error))
		}
		if refiled := setVentKind(app, vent.ID, protocol.VentKindTools); refiled.Success || !strings.Contains(protocol.Deref(refiled.Error), "already sent to attn's maintainers, so its kind stays attn") {
			t.Fatalf("filing a sent vent under tools = success %v, error %q; want refused", refiled.Success, protocol.Deref(refiled.Error))
		}

		link.DropNextEventsReply()
		recordAndAdvance(w, app, uploadInterval)
		if status := analyticsStatus(app); status.LastRefusal == nil {
			t.Fatal("an upload whose reply was lost shows no refusal")
		}
		recordAndAdvance(w, app, uploadInterval)
		status = analyticsStatus(app)
		if status.LastRefusal != nil {
			t.Fatalf("the retried upload was refused: %s", *status.LastRefusal)
		}
		if duplicates := ingest.Metric(t, "attn_ingest_events_duplicate_total"); duplicates < 1 {
			t.Fatalf("the retried batch counted %d duplicates, want the lost batch's records", duplicates)
		}
		assertServerHoldsWhatWasSent(t, clickHouseEvents(t, clickHouse), status)

		link.RefuseNextEvents(http.StatusTooManyRequests, minuteLimitRefusal)
		recordAndAdvance(w, app, uploadInterval)
		refused := analyticsStatus(app)
		refusal := protocol.Deref(refused.LastRefusal)
		if want := "events_per_install_per_minute is 10000, and this batch would make it 10200; retrying in 10m0s"; !strings.Contains(refusal, want) {
			t.Fatalf("the status shows the refusal %q, want it to contain %q", refusal, want)
		}
		if refused.Waiting == 0 {
			t.Fatal("after a refused upload the status shows no records waiting")
		}
		before := len(link.Requests())
		recordAndAdvance(w, app, uploadInterval)
		if after := link.Requests(); len(after) != before {
			t.Fatalf("an upload went out before retry_after_s passed: %v", after[before:])
		}
		recordAndAdvance(w, app, uploadInterval)
		if status := analyticsStatus(app); status.LastRefusal != nil || len(link.Requests()) == before {
			t.Fatalf("once retry_after_s passed the next tick did not upload: refusal %q, requests %v", protocol.Deref(status.LastRefusal), link.Requests()[before:])
		}

		installs := clickHouse.Query(t, "SELECT install_id FROM installs")
		if forget := forgetInstall(app); !forget.Success || protocol.Deref(forget.ServerCopyKept) {
			t.Fatalf("forget: %+v, want it done and the server copy deleted", forget)
		}
		if events, left := clickHouse.Query(t, "SELECT count() FROM events"), clickHouse.Query(t, "SELECT count() FROM installs"); events != "0" || left != "0" {
			t.Fatalf("after forget ClickHouse holds %s events and %s installs", events, left)
		}
		recordAndAdvance(w, app, uploadInterval)
		if now := clickHouse.Query(t, "SELECT install_id FROM installs"); now == "" || now == installs {
			t.Fatalf("after forget the next upload registered %q, want a new install (was %q)", now, installs)
		}
	})
}

func TestForgettingWhileAttnIngestIsUnreachableChangesNothing(t *testing.T) {
	ingest := testworld.StartFakeIngest(t)
	link := ingest.Link(t)
	inWorldUploadingTo(t, link, func(t *testing.T, w *world) {
		app := w.App()
		setSetting(t, app, "analytics.enabled", "true")
		sendAppAction(app, "settings_section", map[string]any{"section": "analytics"})
		setSetting(t, app, "analytics.sharing_enabled", "true")
		w.advance(0)
		installs := ingest.Installs()
		if len(installs) != 1 {
			t.Fatalf("sharing registered the installs %v, want one", installs)
		}

		link.Cut()
		forget := forgetInstall(app)
		if forget.Success || !strings.Contains(protocol.Deref(forget.Error), "Nothing changed on this machine") {
			t.Fatalf("forget while offline = success %v, error %q; want refused saying nothing changed", forget.Success, protocol.Deref(forget.Error))
		}

		link.Restore()
		recordAndAdvance(w, app, uploadInterval)
		if status := analyticsStatus(app); status.LastRefusal != nil {
			t.Fatalf("after a refused forget the install no longer uploads: %s", *status.LastRefusal)
		}
		if now := ingest.Installs(); !slices.Equal(now, installs) {
			t.Fatalf("a refused forget changed the installs from %v to %v", installs, now)
		}
		assertServerHoldsWhatWasSent(t, ingest.Events(), analyticsStatus(app))
	})
}

func TestForgettingAnInstallWhoseTokenFileIsBrokenStartsANewOne(t *testing.T) {
	ingest := testworld.StartFakeIngest(t)
	inWorldUploadingTo(t, ingest.Link(t), func(t *testing.T, w *world) {
		app := w.App()
		setSetting(t, app, "analytics.enabled", "true")
		sendAppAction(app, "settings_section", map[string]any{"section": "analytics"})
		setSetting(t, app, "analytics.sharing_enabled", "true")
		w.advance(0)
		if err := os.WriteFile(filepath.Join(w.Dir, "analytics-token"), []byte(`{"install_id":"`), 0o600); err != nil {
			t.Fatal(err)
		}
		recordAndAdvance(w, app, uploadInterval)
		if refusal := protocol.Deref(analyticsStatus(app).LastRefusal); !strings.Contains(refusal, "Forget this install") {
			t.Fatalf("with a broken token file the upload says %q, want the way out", refusal)
		}

		if forget := forgetInstall(app); !forget.Success || !protocol.Deref(forget.ServerCopyKept) {
			t.Fatalf("forget, which the refusal asks for: %+v, want it done and the server copy kept", forget)
		}
		recordAndAdvance(w, app, uploadInterval)
		if status := analyticsStatus(app); status.LastRefusal != nil || status.LastSentAt == nil {
			t.Fatalf("after the forget the upload says %q and was last sent at %v", protocol.Deref(status.LastRefusal), protocol.Deref(status.LastSentAt))
		}
		if installs := ingest.Installs(); len(installs) != 2 {
			t.Fatalf("attn-ingest knows the installs %v, want the lost one and a new one", installs)
		}
	})
}

func TestTurningSharingOffDuringTheFirstRegistrationSendsNothing(t *testing.T) {
	link := testworld.StartFakeIngest(t).Link(t)
	arrived, release := link.HoldNextRegistration()
	defer release()
	inWorldUploadingTo(t, link, func(t *testing.T, w *world) {
		app := w.App()
		setSetting(t, app, "analytics.enabled", "true")
		sendAppAction(app, "settings_section", map[string]any{"section": "analytics"})
		setSetting(t, app, "analytics.sharing_enabled", "true")
		<-arrived
		setSetting(t, app, "analytics.sharing_enabled", "false")
		release()
		w.advance(3 * uploadInterval)
		for _, request := range link.Requests() {
			if request != "POST /v1/installs" {
				t.Fatalf("after sharing went off mid-registration attn sent %v", link.Requests())
			}
		}
		if status := analyticsStatus(app); status.LastRefusal != nil {
			t.Errorf("withdrawing consent left the refusal %q", *status.LastRefusal)
		}
	})
}

func TestRecordsMadeAfterClearingDuringAnUploadAreStillSent(t *testing.T) {
	ingest := testworld.StartFakeIngest(t)
	link := ingest.Link(t)
	stored, release := link.HoldNextEventsReply()
	defer release()
	inWorldUploadingTo(t, link, func(t *testing.T, w *world) {
		app := w.App()
		setSetting(t, app, "analytics.enabled", "true")
		sendAppAction(app, "settings_section", map[string]any{"section": "analytics"})
		setSetting(t, app, "analytics.sharing_enabled", "true")
		<-stored
		first := ingest.Events()
		cleared := testworld.Request(app, protocol.ClearAnalyticsRecordsMessage{Cmd: protocol.CmdClearAnalyticsRecords, RequestID: "clear"},
			protocol.EventClearAnalyticsRecordsResult, func(r protocol.ClearAnalyticsRecordsResultMessage) bool { return r.RequestID == "clear" })
		if !cleared.Success {
			t.Fatalf("clear: %s", protocol.Deref(cleared.Error))
		}
		sendAppAction(app, "settings_section", map[string]any{"section": "analytics"})
		if status := analyticsStatus(app); status.Records == 0 {
			t.Fatal("nothing was recorded after the clear")
		}
		release()
		w.advance(uploadInterval)
		status := analyticsStatus(app)
		if want, got := first+status.Records-status.Waiting, ingest.Events(); got != want {
			t.Fatalf("attn-ingest holds %d events, want the %d from before the clear plus the %d rows marked sent since", got, first, status.Records-status.Waiting)
		}
	})
}

func TestWithAnalyticsOffNothingIsSentEvenWithSharingOnAndRecordsWaiting(t *testing.T) {
	link := testworld.UnreachableIngestLink(t)
	inWorldUploadingTo(t, link, func(t *testing.T, w *world) {
		app := w.App()
		setSetting(t, app, "analytics.enabled", "true")
		recordAndAdvance(w, app, 0)
		if status := analyticsStatus(app); status.Waiting == 0 {
			t.Fatal("recording left nothing waiting to be sent")
		}
		setSetting(t, app, "analytics.enabled", "false")
		setSetting(t, app, "analytics.sharing_enabled", "true")
		w.advance(3 * uploadInterval)
		if requests := link.Requests(); len(requests) != 0 {
			t.Errorf("with analytics off attn sent %v", requests)
		}
	})
}

func TestTheUserSendsOrKeepsOneVentAndAWithdrawnVentIsNeverSent(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	setSetting(t, app, "analytics.enabled", "true")
	setSetting(t, app, "analytics.share_vents", "true")
	vent := recordInjectedVent(t, w, "attn vent refused my second vent in one turn.")
	if vent.Send != nil {
		t.Fatalf("with Send vents on but sharing off a new vent's send state is %v, want none", *vent.Send)
	}
	if got := streamOutbox(t, app, analytics.StreamVent); len(got) != 0 {
		t.Fatalf("with sharing off the outbox holds vent records %v", got)
	}

	if sent := setVentSend(app, vent.ID, true); !sent.Success {
		t.Fatalf("x send: %s", protocol.Deref(sent.Error))
	}
	testworld.Await(app, protocol.EventVentsUpdated, func(m protocol.VentsUpdatedMessage) bool {
		return len(m.Vents) == 1 && m.Vents[0].Send != nil && *m.Vents[0].Send == protocol.VentSendQueued
	})
	records := streamOutbox(t, app, analytics.StreamVent)
	if len(records) != 1 || records[0].Name != "vent" || records[0].Subject != "" {
		t.Fatalf("after x send the outbox holds %+v, want one vent record with no subject", records)
	}
	var props map[string]json.RawMessage
	if err := json.Unmarshal(records[0].Props, &props); err != nil {
		t.Fatal(err)
	}
	var keys []string
	for key := range props {
		keys = append(keys, key)
	}
	slices.Sort(keys)
	if got, want := strings.Join(keys, ","), "build,experimental,harness,text,turn"; got != want {
		t.Errorf("the vent record carries %s, want exactly %s (harness_version and model when known)", got, want)
	}

	if kept := setVentSend(app, vent.ID, false); !kept.Success {
		t.Fatalf("x keep: %s", protocol.Deref(kept.Error))
	}
	testworld.Await(app, protocol.EventVentsUpdated, func(m protocol.VentsUpdatedMessage) bool { return len(m.Vents) == 1 && m.Vents[0].Send == nil })
	if got := streamOutbox(t, app, analytics.StreamVent); len(got) != 0 {
		t.Fatalf("after x keep the outbox holds vent records %v", got)
	}

	if sent := setVentSend(app, vent.ID, true); !sent.Success {
		t.Fatalf("x send again: %s", protocol.Deref(sent.Error))
	}
	if err := w.Client().WithdrawVent("venting", vent.ID); err != nil {
		t.Fatalf("withdraw: %v", err)
	}
	testworld.Await(app, protocol.EventVentsUpdated, func(m protocol.VentsUpdatedMessage) bool {
		return len(m.Vents) == 1 && m.Vents[0].WithdrawnAt != nil && m.Vents[0].Send == nil
	})
	if got := streamOutbox(t, app, analytics.StreamVent); len(got) != 0 {
		t.Fatalf("after the agent withdrew its queued vent the outbox holds %v", got)
	}
	if sent := setVentSend(app, vent.ID, true); sent.Success || !strings.Contains(protocol.Deref(sent.Error), "withdrawn") {
		t.Fatalf("x send on a withdrawn vent = success %v, error %q; want refused as withdrawn", sent.Success, protocol.Deref(sent.Error))
	}
}

func TestFilingAQueuedVentUnderToolsTakesItOutOfTheUpload(t *testing.T) {
	ingest := testworld.StartFakeIngest(t)
	inWorldUploadingTo(t, ingest.Link(t), func(t *testing.T, w *world) {
		app := w.App()
		setSetting(t, app, "analytics.enabled", "true")
		setSetting(t, app, "analytics.sharing_enabled", "true")
		setSetting(t, app, "analytics.share_vents", "true")
		vent := recordInjectedVent(t, w, "the ship-pr skill links a missing skill")
		if vent.Send == nil || *vent.Send != protocol.VentSendQueued {
			t.Fatalf("with sharing and Send vents on a new vent's send state is %v, want queued", vent.Send)
		}

		if refiled := setVentKind(app, vent.ID, protocol.VentKindTools); !refiled.Success {
			t.Fatalf("filing the queued vent under tools: %s", protocol.Deref(refiled.Error))
		}
		testworld.Await(app, protocol.EventVentsUpdated, func(m protocol.VentsUpdatedMessage) bool {
			return len(m.Vents) == 1 && m.Vents[0].Kind == protocol.VentKindTools && m.Vents[0].Send == nil
		})
		w.advance(uploadInterval)

		batches := ingest.Batches()
		if len(batches) == 0 {
			t.Fatal("the upload sent nothing, so it cannot show the vent stayed out of it")
		}
		for _, batch := range batches {
			for _, record := range batch.Records {
				if record.Stream == analytics.StreamVent {
					t.Errorf("after filing the vent under tools the upload carried the vent record %+v", record)
				}
			}
		}
	})
}

func TestAQueuedVentsRecordIsListedOnlyInItsProfile(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "analytics.enabled", "true")
	setSetting(t, app, "analytics.sharing_enabled", "true")
	setSetting(t, app, "analytics.share_vents", "true")
	side := w.AppOn(string(createProfile(app, "Side").ID))
	session := w.Spawn(app, fakeagent.Claude, w.Path("home"))
	w.Launched(session)
	if _, err := w.Client().RecordVent(protocol.SessionID(session), protocol.VentKindAttn, "the home profile's private vent"); err != nil {
		t.Fatalf("vent: %v", err)
	}
	if got := streamOutbox(t, app, analytics.StreamVent); len(got) != 1 {
		t.Fatalf("the vent's own profile lists %d vent records, want 1", len(got))
	}
	if got := streamOutbox(t, side, analytics.StreamVent); len(got) != 0 {
		t.Fatalf("another profile lists the vent records %+v", got)
	}
	for _, row := range listAnalyticsRecords(side, protocol.ListAnalyticsRecordsMessage{Limit: 1000}).Records {
		if strings.Contains(row.Record, "private vent") {
			t.Fatalf("another profile's All records shows %s", row.Record)
		}
	}
}

func TestAVentWhoseRecordAttnIngestWouldRefuseIsNeverQueued(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	setSetting(t, app, "analytics.enabled", "true")
	setSetting(t, app, "analytics.sharing_enabled", "true")
	vent := recordInjectedVent(t, w, strings.Repeat("<", 10880))
	sent := setVentSend(app, vent.ID, true)
	if want := "attn-ingest takes records of up to 65536 bytes"; sent.Success || !strings.Contains(protocol.Deref(sent.Error), want) {
		t.Fatalf("x send on a vent of escaped markup = success %v, error %q; want refused naming %q", sent.Success, protocol.Deref(sent.Error), want)
	}
	if got := streamOutbox(t, app, analytics.StreamVent); len(got) != 0 {
		t.Fatalf("the refused vent left records %v", got)
	}
}

func setVentSend(app *testworld.Peer, ventID string, send bool) protocol.SetVentSendResultMessage {
	app.T.Helper()
	requestID := "send-" + strconv.FormatBool(send) + "-" + strconv.FormatInt(time.Now().UnixNano(), 10)
	return testworld.Request(app, protocol.SetVentSendMessage{Cmd: protocol.CmdSetVentSend, RequestID: requestID, VentID: ventID, Send: send},
		protocol.EventSetVentSendResult, func(r protocol.SetVentSendResultMessage) bool { return r.RequestID == requestID })
}

func recordAndAdvance(w *world, app *testworld.Peer, d time.Duration) {
	w.T.Helper()
	sendAppAction(app, "settings_section", map[string]any{"section": "analytics"})
	w.advance(d)
}

func recordInjectedVent(t *testing.T, w *world, text string) protocol.Vent {
	t.Helper()
	if err := w.InjectSession("venting", "venting", w.Path("venting"), "claude"); err != nil {
		t.Fatal(err)
	}
	vent, err := w.Client().RecordVent("venting", protocol.VentKindAttn, text)
	if err != nil {
		t.Fatalf("vent: %v", err)
	}
	return *vent
}

func forgetInstall(app *testworld.Peer) protocol.ForgetAnalyticsInstallResultMessage {
	app.T.Helper()
	return testworld.Request(app, protocol.ForgetAnalyticsInstallMessage{Cmd: protocol.CmdForgetAnalyticsInstall, RequestID: "forget"},
		protocol.EventForgetAnalyticsInstallResult, func(r protocol.ForgetAnalyticsInstallResultMessage) bool { return r.RequestID == "forget" })
}

func assertServerHoldsWhatWasSent(t *testing.T, stored int, status protocol.GetAnalyticsStatusResultMessage) {
	t.Helper()
	if sent := status.Records - status.Waiting; stored != sent {
		t.Fatalf("attn-ingest holds %d events, want the %d rows this machine marked sent", stored, sent)
	}
}

func clickHouseEvents(t *testing.T, clickHouse testworld.ClickHouse) int {
	t.Helper()
	stored, err := strconv.Atoi(clickHouse.Query(t, "SELECT count() FROM events FINAL"))
	if err != nil {
		t.Fatal(err)
	}
	return stored
}

func TestInstancesOtherThanProductionUploadNowhereUnlessToldWhere(t *testing.T) {
	for _, row := range []struct{ name, instance, wantNamed string }{
		{"a named instance", "dev", "this is instance dev, not production"},
		{"the unnamed instance on another data folder", "", "this is data folder "},
	} {
		t.Run(row.name, func(t *testing.T) {
			t.Setenv("ATTN_INSTANCE", row.instance)
			t.Setenv(config.AnalyticsIngestURLEnv, "")
			inWorld(t, func(t *testing.T, w *world) {
				app := w.App()
				setSetting(t, app, "analytics.enabled", "true")
				setSetting(t, app, "analytics.sharing_enabled", "true")
				recordAndAdvance(w, app, uploadInterval)
				status := analyticsStatus(app)
				if status.IngestURL != "http://127.0.0.1:1" {
					t.Errorf("uploads go to %q, want the unreachable address", status.IngestURL)
				}
				reason := protocol.Deref(status.IngestOffReason)
				if !strings.Contains(reason, row.wantNamed) || !strings.Contains(reason, config.AnalyticsIngestURLEnv+"=<url>") {
					t.Errorf("the app is told %q; want it to name %q and how to upload", reason, row.wantNamed)
				}
				if refusal := protocol.Deref(status.LastRefusal); !strings.Contains(refusal, "127.0.0.1:1") {
					t.Errorf("the upload failed with %q; want it to have gone to the unreachable address", refusal)
				}
			})
		})
	}
}
