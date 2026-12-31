package main_test

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func setPhoneAccess(t *testing.T, app *testworld.Peer, on bool) {
	t.Helper()
	value, id := "false", "phone-access-off"
	if on {
		value, id = "true", "phone-access-on"
	}
	result := testworld.Request(app, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: "phone_access_enabled", Value: value, RequestID: protocol.Ptr(id)},
		protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == id })
	if !protocol.Deref(result.Success) {
		t.Fatal(protocol.Deref(result.Error))
	}
}

func linkConnected(m protocol.PhonesUpdatedMessage) bool {
	return m.Link.State == protocol.PhoneLinkStateConnected
}

func beginPairing(t *testing.T, app *testworld.Peer, profileID, id string) protocol.PhonePairingCode {
	t.Helper()
	result := testworld.Request(app, protocol.PhonePairBeginMessage{Cmd: protocol.CmdPhonePairBegin, RequestID: id, ProfileID: protocol.ProfileID(profileID)},
		protocol.EventPhonePairBeginResult, func(m protocol.PhonePairBeginResultMessage) bool { return m.RequestID == id })
	if !result.Success {
		t.Fatalf("phone_pair_begin: %s", protocol.Deref(result.Error))
	}
	return *result.PairingCode
}

func pairingOf(m protocol.PhonesUpdatedMessage, phoneID string) (protocol.PhonePairing, bool) {
	for _, pairing := range m.Pairings {
		if pairing.DeviceID == phoneID {
			return pairing, true
		}
	}
	return protocol.PhonePairing{}, false
}

func TestAPhonePairsReconnectsAndIsRevoked(t *testing.T) {
	t.Parallel()
	cloud := testworld.StartCloud(t)
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
	s.Start()
	app := s.App()
	profile := app.SelectedProfile()

	setPhoneAccess(t, app, true)
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)
	pairingCode := beginPairing(t, app, profile, "pair-1")
	qr := testworld.ParsePhoneQR(t, pairingCode.Qr)
	if qr.ProfileID != profile || qr.Cloud != cloud.HomeURL {
		t.Fatalf("QR = %+v, want profile %s and cloud %s", qr, profile, cloud.HomeURL)
	}

	phone := testworld.NewPhone(t, cloud, "Test iPhone")
	socket, err := phone.DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	paired := len(app.Log())
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	if welcome := socket.Hello(); welcome.Profile.ID != profile {
		t.Fatalf("welcome = %+v, want profile %s", welcome, profile)
	}
	listed := testworld.AwaitSince(app, paired, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		pairing, ok := pairingOf(m, phone.PhoneID())
		return ok && pairing.Connected
	})
	if pairing, _ := pairingOf(listed, phone.PhoneID()); pairing.Name != "Test iPhone" || string(pairing.ProfileID) != profile || len(listed.PairingCodes) != 0 {
		t.Fatalf("after pairing: pairing %+v, pairing codes %+v", pairing, listed.PairingCodes)
	}

	t.Run("reconnects after the Cloud Relay socket is cut", func(t *testing.T) {
		reconnected := len(app.Log())
		if cut := cloud.Cut(); cut != 1 {
			t.Fatalf("cut %d home connections, want 1", cut)
		}
		socket.AwaitPresence(true)
		testworld.AwaitSince(app, reconnected, protocol.EventPhonesUpdated, linkConnected)
		if err := socket.Resume(qr); err != nil {
			t.Fatal(err)
		}
		if welcome := socket.Hello(); welcome.Profile.ID != profile {
			t.Fatalf("welcome after reconnect = %+v", welcome)
		}
	})

	t.Run("refuses a second use of the pairing secret", func(t *testing.T) {
		if _, err := testworld.NewPhone(t, cloud, "Second phone").Dial(qr); !errors.Is(err, testworld.ErrNotAdmitted) {
			t.Fatalf("dial with the window closed = %v, want the Cloud Relay's 4403", err)
		}
		window := testworld.ParsePhoneQR(t, beginPairing(t, app, profile, "pair-2").Qr)
		if _, err := testworld.NewPhone(t, cloud, "Second phone").DialToPair(qr); !errors.Is(err, testworld.ErrNotAdmitted) {
			t.Fatalf("dial with the used code's token = %v, want the Cloud Relay's 4403", err)
		}
		second, err := testworld.NewPhone(t, cloud, "Second phone").DialToPair(window)
		if err != nil {
			t.Fatal(err)
		}
		if code := closeCode(t, second.Pair(qr)); code != 4000 {
			t.Fatalf("second use of the secret through another code's window closed with %d, want the home's close (4000)", code)
		}
	})

	t.Run("refuses the phone after revoke", func(t *testing.T) {
		revoke := protocol.PhonePairingRevokeMessage{Cmd: protocol.CmdPhonePairingRevoke, RequestID: "revoke", DeviceID: phone.PhoneID(), ProfileID: protocol.ProfileID(profile)}
		revoked := len(app.Log())
		result := testworld.Request(app, revoke, protocol.EventPhonePairingRevokeResult, func(m protocol.PhonePairingRevokeResultMessage) bool { return m.RequestID == "revoke" })
		if !result.Success {
			t.Fatal(protocol.Deref(result.Error))
		}
		if code := socket.AwaitClosed(); code != cloudRelayRefused {
			t.Fatalf("revoked phone's socket closed with %d, want the Cloud Relay's %d", code, cloudRelayRefused)
		}
		testworld.AwaitSince(app, revoked, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
			_, ok := pairingOf(m, phone.PhoneID())
			return !ok
		})
		window := testworld.ParsePhoneQR(t, beginPairing(t, app, profile, "pair-3").Qr)
		again, err := phone.DialToPair(window)
		if err != nil {
			t.Fatal(err)
		}
		if code := closeCode(t, again.Resume(qr)); code != 4000 {
			t.Fatalf("revoked phone's handshake closed with %d, want the home's close (4000)", code)
		}
	})
}

func TestAPhoneThatForgetsItsPairingRevokesItOnTheHomeAndGetsNoMorePushes(t *testing.T) {
	t.Parallel()
	cloud := testworld.StartCloud(t)
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Vars = append(s.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
	s.Start()
	app := s.App()
	profile := app.SelectedProfile()
	enableAsks(t, app)
	setPhoneAccess(t, app, true)
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)

	kept := pairPhone(t, app, cloud, profile, "iPad")
	qr := testworld.ParsePhoneQR(t, beginPairing(t, app, profile, "pair-forgetting").Qr)
	forgetting := testworld.NewPhone(t, cloud, "iPhone")
	socket, err := forgetting.DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	socket.Hello()
	socket.RegisterForPush()
	session := s.Spawn(app, fakeagent.Claude, s.Path("shop"), labelled("builder"))
	s.Launched(session)

	revoked := len(app.Log())
	socket.Send(homegateway.HomeGatewayPairingRevoke{Cmd: "pairing_revoke", RequestID: "forget"})
	var result homegateway.HomeGatewayPairingRevokeResult
	for result.RequestID != "forget" {
		message, err := socket.Next()
		if err != nil {
			t.Fatalf("awaiting the answer to pairing_revoke: %v", err)
		}
		_ = json.Unmarshal(message, &result)
	}
	if result.Event != "pairing_revoke_result" || result.Error != nil {
		t.Fatalf("pairing_revoke got %+v, want a result with no error", result)
	}
	if code := socket.AwaitClosed(); code != cloudRelayRefused {
		t.Fatalf("the phone's socket after its revoke closed with %d, want the Cloud Relay's %d", code, cloudRelayRefused)
	}
	testworld.AwaitSince(app, revoked, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		_, listed := pairingOf(m, forgetting.PhoneID())
		_, stays := pairingOf(m, kept.PhoneID())
		return !listed && stays
	})

	openAsk(t, s, session, "Ship the discount field?")
	last := openAsk(t, s, session, "Ship the coupon field?")
	pushed := awaitPushesUntil(t, cloud, []*testworld.Phone{kept, forgetting}, func(p openedPush) bool {
		return p.phone == kept.PhoneID() && p.note.AskID == last
	})
	for _, push := range pushed {
		if push.phone == forgetting.PhoneID() {
			t.Fatalf("pushes after the phone revoked its pairing = %+v, want none to %s", pushed, forgetting.PhoneID())
		}
	}
}

func TestARevokeReachesAPhoneBetweenItsHandshakeAndHello(t *testing.T) {
	t.Parallel()
	cloud := testworld.StartCloud(t)
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
	s.Start()
	app := s.App()
	profile := app.SelectedProfile()
	setPhoneAccess(t, app, true)
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)
	qr := testworld.ParsePhoneQR(t, beginPairing(t, app, profile, "pair").Qr)
	phone := testworld.NewPhone(t, cloud, "Test iPhone")
	paired, err := phone.DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := paired.Pair(qr); err != nil {
		t.Fatal(err)
	}
	paired.Hello()

	window := testworld.ParsePhoneQR(t, beginPairing(t, app, profile, "window-open").Qr)
	resumed, err := phone.DialToPair(window)
	if err != nil {
		t.Fatal(err)
	}
	if err := resumed.Resume(qr); err != nil {
		t.Fatal(err)
	}
	result := testworld.Request(app, protocol.PhonePairingRevokeMessage{Cmd: protocol.CmdPhonePairingRevoke, RequestID: "revoke", DeviceID: phone.PhoneID(), ProfileID: protocol.ProfileID(profile)},
		protocol.EventPhonePairingRevokeResult, func(m protocol.PhonePairingRevokeResultMessage) bool { return m.RequestID == "revoke" })
	if !result.Success {
		t.Fatal(protocol.Deref(result.Error))
	}
	resumed.Send(map[string]any{"cmd": "hello", "api": 1, "device_id": phone.PhoneID()})
	if message, err := resumed.Next(); err == nil {
		t.Fatalf("a revoked phone's hello was answered: %s", message)
	} else if code := websocket.CloseStatus(err); code != 4000 {
		t.Fatalf("a revoked phone's hello ended with %v, want the home's close (4000)", err)
	}
}

func TestDeletingAProfileForgetsItsPhonesAndClosesItsPairingWindow(t *testing.T) {
	t.Parallel()
	cloud := testworld.StartCloud(t)
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
	s.Start()
	app := s.App()
	setPhoneAccess(t, app, true)
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)

	created := testworld.Request(app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, Name: "Work", RequestID: "work"},
		protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool { return m.RequestID == "work" })
	if created.Profile == nil {
		t.Fatalf("profile_create: %s", protocol.Deref(created.Error))
	}
	work := *created.Profile
	workApp := s.AppOn(string(work.ID))
	qr := testworld.ParsePhoneQR(t, beginPairing(t, workApp, string(work.ID), "pair-work").Qr)
	phone := testworld.NewPhone(t, cloud, "Work phone")
	socket, err := phone.DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	socket.Hello()
	workWindow := openWindow(t, workApp, string(work.ID), "pair-work-2")
	workHolder := holdSocket(t, cloud, workWindow)
	window := testworld.ParsePhoneQR(t, beginPairing(t, app, app.SelectedProfile(), "window-open").Qr)

	forgotten := len(workApp.Log())
	deleted := testworld.Request(app, protocol.ProfileDeleteMessage{Cmd: protocol.CmdProfileDelete, ProfileID: work.ID, ExpectedRevision: int(work.Revision), RequestID: "delete-work"},
		protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool { return m.RequestID == "delete-work" })
	if deleted.Error != nil {
		t.Fatalf("profile_delete: %s", *deleted.Error)
	}
	if code := socket.AwaitClosed(); code != cloudRelayRefused {
		t.Fatalf("the deleted profile's phone closed with %d, want the Cloud Relay's %d", code, cloudRelayRefused)
	}
	expectLapsed(t, cloud, workHolder, workWindow)
	testworld.AwaitSince(workApp, forgotten, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		_, ok := pairingOf(m, phone.PhoneID())
		return !ok
	})
	again, err := phone.DialToPair(window)
	if err != nil {
		t.Fatal(err)
	}
	if code := closeCode(t, again.Resume(qr)); code != 4000 {
		t.Fatalf("the deleted profile's phone reconnected; its handshake closed with %d, want the home's close (4000)", code)
	}
}

func TestOnlyTheHomeConnectsToTheCloud(t *testing.T) {
	homeCloud, outpostCloud := testworld.StartCloud(t), testworld.StartCloud(t)
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	home.Vars = append(home.Vars, "ATTN_CLOUD_URL="+homeCloud.HomeURL)
	outpost.Vars = append(outpost.Vars, "ATTN_CLOUD_URL="+outpostCloud.HomeURL)
	pair := testworld.PrepareOutpostPair(t, home, outpost)

	outpost.Start()
	outpostApp := outpost.App()
	setPhoneAccess(t, outpostApp, true)
	testworld.Await(outpostApp, protocol.EventPhonesUpdated, linkConnected)

	mark := outpostApp.EventCount()
	home.Start()
	pair.Connect()
	dropped := testworld.AwaitSince(outpostApp, mark, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateOff && (m.Link.Error == nil || strings.Contains(*m.Link.Error, "this daemon is an outpost"))
	})
	if dropped.Link.State != protocol.PhoneLinkStateOff {
		t.Fatalf("former home kept its phone link after enrolling as an outpost: %+v", dropped.Link)
	}
	if open := outpostCloud.Open(); open != 0 {
		t.Fatalf("the outpost kept %d connections to the Cloud after enrolling", open)
	}
	for drained := false; !drained; {
		select {
		case <-outpostCloud.Dials():
		default:
			drained = true
		}
	}

	setPhoneAccess(t, pair.App, true)
	testworld.Await(pair.App, protocol.EventPhonesUpdated, linkConnected)
	refused := testworld.Await(outpostApp, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateOff && m.Link.Error != nil
	})
	if !strings.Contains(*refused.Link.Error, "this daemon is an outpost") {
		t.Fatalf("outpost's phone link = %+v, want it off for being an outpost", refused.Link)
	}
	if open := outpostCloud.Open(); open != 0 {
		t.Fatalf("the outpost holds %d connections to the Cloud", open)
	}
	select {
	case <-outpostCloud.Dials():
		t.Fatal("the outpost dialed the Cloud")
	default:
	}
}

func TestUnreadableCloudKeysAreShownAndKept(t *testing.T) {
	t.Parallel()
	cloud := testworld.StartCloud(t)
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
	broken := []byte("not a key")
	if err := os.WriteFile(filepath.Join(s.Dir, "cloud_sign_key"), broken, 0o600); err != nil {
		t.Fatal(err)
	}
	s.Start()
	app := s.App()

	setPhoneAccess(t, app, true)
	shown := testworld.Request(app, protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.Error != nil
	})
	if shown.Link.State != protocol.PhoneLinkStateOff || !strings.Contains(*shown.Link.Error, "cloud_sign_key holds 9 bytes") || !strings.Contains(*shown.Link.Error, "Move cloud_sign_key and cloud_noise_key out of") {
		t.Fatalf("link = %+v, want it off with the key's problem and the way out", shown.Link)
	}
	result := testworld.Request(app, protocol.PhonePairBeginMessage{Cmd: protocol.CmdPhonePairBegin, RequestID: "pair", ProfileID: protocol.ProfileID(app.SelectedProfile())},
		protocol.EventPhonePairBeginResult, func(m protocol.PhonePairBeginResultMessage) bool { return m.RequestID == "pair" })
	if result.Success || protocol.Deref(result.Error) != *shown.Link.Error {
		t.Fatalf("phone_pair_begin = %+v, want the key's problem", result)
	}
	if kept, err := os.ReadFile(filepath.Join(s.Dir, "cloud_sign_key")); err != nil || string(kept) != string(broken) {
		t.Fatalf("cloud_sign_key now holds %q (%v); attn must leave an unreadable key in place", kept, err)
	}
	if cloud.Open() != 0 {
		t.Fatalf("the home holds %d connections to the Cloud without its keys", cloud.Open())
	}
}

func TestPhoneAccessOffHoldsNoConnectionToTheCloud(t *testing.T) {
	t.Parallel()
	cloud := testworld.StartCloud(t)
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
	s.Start()
	app := s.App()

	off := testworld.Request[protocol.PhonesUpdatedMessage](app, protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, nil)
	if off.Link.State != protocol.PhoneLinkStateOff || cloud.Open() != 0 {
		t.Fatalf("phone access off: link %+v, %d connections to the Cloud", off.Link, cloud.Open())
	}
	select {
	case <-cloud.Dials():
		t.Fatal("the home dialed the Cloud with phone access off")
	default:
	}

	setPhoneAccess(t, app, true)
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)
	setPhoneAccess(t, app, false)
	guard := time.After(fakeagent.HangGuard)
	for cloud.Open() > 0 {
		select {
		case <-cloud.Closed():
		case <-guard:
			t.Fatalf("%d of the home's connections to the Cloud stayed open %s after phone access turned off", cloud.Open(), fakeagent.HangGuard)
		}
	}
	turnedOff := testworld.Request(app, protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateOff
	})
	if open := cloud.Open(); open != 0 {
		t.Fatalf("after turning phone access off: link %+v, %d connections to the Cloud", turnedOff.Link, open)
	}
}

func closeCode(t *testing.T, err error) websocket.StatusCode {
	t.Helper()
	if !errors.Is(err, testworld.ErrHandshakeRefused) {
		t.Fatalf("the handshake ended with %v; want the home's refusal before its close", err)
	}
	return websocket.CloseStatus(err)
}

func TestTheHomeLeavesAPhoneAppFromBeforeTheHybridHandshakeUnansweredAndSaysToUpdateIt(t *testing.T) {
	t.Parallel()
	cloud := testworld.StartCloud(t)
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
	s.Start()
	app := s.App()
	home := app.SelectedProfile()
	work := addProfile(t, app, "Work").ID
	workApp := s.AppOn(string(work))
	setPhoneAccess(t, app, true)
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)

	t.Run("on the pairing code the old app scanned, and no other profile's", func(t *testing.T) {
		qr := testworld.ParsePhoneQR(t, beginPairing(t, app, home, "old-pair").Qr)
		beginPairing(t, workApp, string(work), "work-pair")
		socket, err := testworld.NewPhone(t, cloud, "Old iPhone").DialToPair(qr)
		if err != nil {
			t.Fatal(err)
		}
		offered := len(app.Log())
		socket.OfferClassicalPair(qr)
		testworld.AwaitSince(app, offered, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
			return len(m.PairingCodes) == 1 && string(m.PairingCodes[0].ProfileID) == home && protocol.Deref(m.PairingCodes[0].OldPhoneApp)
		})
		workPhones := testworld.Request[protocol.PhonesUpdatedMessage](s.AppOn(string(work)), protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, nil)
		if len(workPhones.PairingCodes) != 1 || workPhones.PairingCodes[0].ProfileID != work || protocol.Deref(workPhones.PairingCodes[0].OldPhoneApp) {
			t.Fatalf("work pairing codes = %+v, want one unaffected code for %s", workPhones.PairingCodes, work)
		}
	})

	t.Run("on the pairing of the profile the old app reconnects to, and no other", func(t *testing.T) {
		phone := testworld.NewPhone(t, cloud, "iPhone")
		qrs := map[string]testworld.PhoneQR{}
		for _, target := range []struct {
			peer    *testworld.Peer
			profile string
		}{{app, home}, {workApp, string(work)}} {
			qr := testworld.ParsePhoneQR(t, beginPairing(t, target.peer, target.profile, "pair-"+target.profile).Qr)
			paired, err := phone.DialToPair(qr)
			if err != nil {
				t.Fatal(err)
			}
			if err := paired.Pair(qr); err != nil {
				t.Fatal(err)
			}
			paired.Hello()
			qrs[target.profile] = qr
		}
		oldApp := func(m protocol.PhonesUpdatedMessage, profile string) (bool, bool) {
			for _, pairing := range m.Pairings {
				if pairing.DeviceID == phone.PhoneID() && string(pairing.ProfileID) == profile {
					return protocol.Deref(pairing.OldPhoneApp), true
				}
			}
			return false, false
		}

		downgraded, err := phone.Dial(qrs[string(work)])
		if err != nil {
			t.Fatal(err)
		}
		offered := len(workApp.Log())
		downgraded.OfferClassicalResume(qrs[string(work)])
		testworld.AwaitSince(workApp, offered, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
			old, ok := oldApp(m, string(work))
			return ok && old
		})
		homePhones := testworld.Request[protocol.PhonesUpdatedMessage](s.App(), protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, nil)
		if old, ok := oldApp(homePhones, home); !ok || old {
			t.Fatalf("home pairings = %+v, want %s unaffected", homePhones.Pairings, home)
		}

		updated, err := phone.Dial(qrs[string(work)])
		if err != nil {
			t.Fatal(err)
		}
		answered := len(workApp.Log())
		if err := updated.Resume(qrs[string(work)]); err != nil {
			t.Fatal(err)
		}
		updated.Hello()
		testworld.AwaitSince(workApp, answered, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
			old, ok := oldApp(m, string(work))
			return ok && !old
		})
		homePhones = testworld.Request[protocol.PhonesUpdatedMessage](s.App(), protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, nil)
		if old, ok := oldApp(homePhones, home); !ok || old {
			t.Fatalf("home pairings after update = %+v, want %s unaffected", homePhones.Pairings, home)
		}
	})
}

func TestAPhoneThatReconnectsWhileTheHomeStartsOpensItsTerminalOnceTheHomeHasRecovered(t *testing.T) {
	t.Parallel()
	cloud := testworld.StartCloud(t)
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
	s.Start()
	app := s.App()
	profile := app.SelectedProfile()
	setPhoneAccess(t, app, true)
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)
	qr := testworld.ParsePhoneQR(t, beginPairing(t, app, profile, "pair").Qr)
	socket, err := testworld.NewPhone(t, cloud, "Test iPhone").DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	socket.Hello()
	shell := s.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), s.Path("shop"))
	terminal := app.Terminal(shell)
	app.TypeLine(shell, "echo before-$((1+1))")
	app.AwaitScreen(shell, "before-2")

	s.Stop()
	socket.AwaitPresence(false)
	starting := s.PauseAt(pausepoint.DaemonEnrollmentLoaded)
	ready := s.StartHeldBeforeReady(starting)
	socket.AwaitPresence(true)
	if err := socket.Resume(qr); err != nil {
		t.Fatal(err)
	}
	socket.Send(homegateway.HomeGatewayHello{Cmd: "hello", API: homegateway.APIVersion, DeviceID: "phone"})
	socket.Send(homegateway.TerminalAttach{Cmd: "terminal_attach", TerminalID: terminal, Cols: 50, Rows: 30, Credit: 256 << 10})
	starting.Release()
	ready()

	for {
		raw, err := socket.Next()
		if err != nil {
			t.Fatalf("waiting for the terminal's screen: %v", err)
		}
		var head struct {
			Event string `json:"event"`
		}
		_ = json.Unmarshal(raw, &head)
		switch head.Event {
		case "terminal_screen":
			var screen homegateway.TerminalScreen
			_ = json.Unmarshal(raw, &screen)
			ansi, _ := base64.StdEncoding.DecodeString(screen.Ansi)
			if !strings.Contains(string(ansi), "before-2") {
				t.Fatalf("the screen after the restart shows %q, want the shell's earlier output", ansi)
			}
			return
		case "terminal_error":
			t.Fatalf("the phone's attach during the restart was refused: %s", raw)
		}
	}
}

func TestAPhonesOutpostTerminalComesBackWhenTheOutpostAnswersAgain(t *testing.T) {
	t.Setenv("ATTN_TEST_CLOUD_URL", "")
	cloud := testworld.StartCloud(t)
	home, remote := testworld.NewStack(t), testworld.NewStack(t)
	home.Vars = append(home.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
	pair := testworld.PrepareOutpostPair(t, home, remote)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	shell := home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), remote.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &pair.Host })
	terminal := app.Terminal(shell)
	setPhoneAccess(t, app, true)
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)
	qr := testworld.ParsePhoneQR(t, beginPairing(t, app, app.SelectedProfile(), "pair").Qr)
	socket, err := testworld.NewPhone(t, cloud, "Test iPhone").DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	socket.Hello()
	var output bytes.Buffer
	next := func(event string) json.RawMessage {
		t.Helper()
		for {
			raw, err := socket.Next()
			if err != nil {
				t.Fatalf("waiting for %s: %v", event, err)
			}
			if len(raw) > 2 && raw[0] == protocol.BinaryFrameTypePtyOutput {
				if _, _, data, err := protocol.DecodePtyOutputFrame(raw); err == nil {
					output.Write(data)
				}
				if event == "" {
					return raw
				}
				continue
			}
			var head struct {
				Event string `json:"event"`
			}
			_ = json.Unmarshal(raw, &head)
			if head.Event == "terminal_ended" {
				t.Fatalf("the home ended the outpost's terminal while the outpost was only away: %s", raw)
			}
			if head.Event == event {
				return raw
			}
		}
	}
	socket.Send(homegateway.TerminalAttach{Cmd: "terminal_attach", TerminalID: terminal, Cols: 50, Rows: 30, Credit: 256 << 10})
	next("terminal_screen")

	mark := app.EventCount()
	pair.Disconnect()
	outpostStateSince(app, "outpost", protocol.OutpostStateLost, mark)
	next("terminal_error")
	pair.Reconnect()
	defer home.FireTimers(bridge.RetryTimer)()
	outpostStateSince(app, "outpost", protocol.OutpostStateConnected, mark)
	next("terminal_screen")

	socket.Send(homegateway.TerminalInput{Cmd: "terminal_input", TerminalID: terminal, Data: "printf 'back-%s\\n' again\r"})
	for !strings.Contains(output.String(), "back-again") {
		next("")
	}

	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(shell)})
	for {
		raw, err := socket.Next()
		if err != nil {
			t.Fatalf("waiting for the closed session's terminal to end: %v", err)
		}
		var ended homegateway.TerminalEnded
		if json.Unmarshal(raw, &ended) == nil && ended.Event == "terminal_ended" && ended.TerminalID == terminal {
			return
		}
	}
}

func TestMovingTheCloudKeysAsideStartsAFreshRegistration(t *testing.T) {
	t.Parallel()
	cloud := testworld.StartCloud(t)
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
	s.Start()
	app := s.App()
	setPhoneAccess(t, app, true)
	first := testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)
	setPhoneAccess(t, app, false)

	aside := t.TempDir()
	for _, name := range []string{"cloud_sign_key", "cloud_noise_key"} {
		if err := os.Rename(filepath.Join(s.Dir, name), filepath.Join(aside, name)); err != nil {
			t.Fatal(err)
		}
	}
	reconnected := len(app.Log())
	setPhoneAccess(t, app, true)
	again := testworld.AwaitSince(app, reconnected, protocol.EventPhonesUpdated, linkConnected)
	if protocol.Deref(again.Link.HomeID) == "" || protocol.Deref(again.Link.HomeID) == protocol.Deref(first.Link.HomeID) {
		t.Fatalf("home id after new keys = %q, want a new registration (was %q)", protocol.Deref(again.Link.HomeID), protocol.Deref(first.Link.HomeID))
	}
}
