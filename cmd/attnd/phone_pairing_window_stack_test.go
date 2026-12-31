package main_test

import (
	"errors"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const cloudRelayRefused = 4403

func startPairingStack(t *testing.T) (*testworld.Cloud, *testworld.Stack, *testworld.Peer) {
	t.Helper()
	cloud := testworld.StartCloud(t)
	s := testworld.NewStack(t)
	s.Vars = append(s.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
	s.Start()
	app := s.App()
	setPhoneAccess(t, app, true)
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)
	return cloud, s, app
}

func startPairingHome(t *testing.T) (*testworld.Cloud, *testworld.Peer) {
	t.Helper()
	cloud, _, app := startPairingStack(t)
	return cloud, app
}

func addProfile(t *testing.T, app *testworld.Peer, name string) protocol.Profile {
	t.Helper()
	created := testworld.Request(app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, Name: name, RequestID: "create-" + name},
		protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool { return m.RequestID == "create-"+name })
	if created.Profile == nil {
		t.Fatalf("profile_create: %s", protocol.Deref(created.Error))
	}
	return *created.Profile
}

func cancelPairing(t *testing.T, app *testworld.Peer, profileID, id string) {
	t.Helper()
	result := testworld.Request(app, protocol.PhonePairCancelMessage{Cmd: protocol.CmdPhonePairCancel, RequestID: id, ProfileID: protocol.ProfileID(profileID)},
		protocol.EventPhonePairCancelResult, func(m protocol.PhonePairCancelResultMessage) bool { return m.RequestID == id })
	if !result.Success {
		t.Fatalf("phone_pair_cancel: %s", protocol.Deref(result.Error))
	}
}

func openWindow(t *testing.T, app *testworld.Peer, profileID, id string) testworld.PhoneQR {
	t.Helper()
	return testworld.ParsePhoneQR(t, beginPairing(t, app, profileID, id).Qr)
}

func holdSocket(t *testing.T, cloud *testworld.Cloud, qr testworld.PhoneQR) *testworld.PhoneSocket {
	t.Helper()
	socket, err := testworld.NewPhone(t, cloud, "QR holder").DialToPair(qr)
	if err != nil {
		t.Fatalf("dial with a live relay token: %v", err)
	}
	return socket
}

func expectLapsed(t *testing.T, cloud *testworld.Cloud, socket *testworld.PhoneSocket, qr testworld.PhoneQR) {
	t.Helper()
	if code := socket.AwaitClosed(); code != cloudRelayRefused {
		t.Fatalf("the lapsed window's socket closed with %d, want the Cloud Relay's %d", code, cloudRelayRefused)
	}
	if _, err := testworld.NewPhone(t, cloud, "Latecomer").DialToPair(qr); !errors.Is(err, testworld.ErrNotAdmitted) {
		t.Fatalf("dial after the window lapsed = %v, want the Cloud Relay's 4403", err)
	}
}

func TestCancellingAPairingCodeClosesItsWindowAtTheCloudRelay(t *testing.T) {
	t.Parallel()
	cloud, app := startPairingHome(t)
	profile := app.SelectedProfile()
	qr := openWindow(t, app, profile, "pair")
	socket := holdSocket(t, cloud, qr)

	listed := len(app.Log())
	cancelPairing(t, app, profile, "cancel")

	expectLapsed(t, cloud, socket, qr)
	testworld.AwaitSince(app, listed, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool { return len(m.PairingCodes) == 0 })

	cancelPairing(t, app, profile, "cancel-again")
	after := openWindow(t, app, profile, "pair-after")
	phone := testworld.NewPhone(t, cloud, "Test iPhone")
	paired, err := phone.DialToPair(after)
	if err != nil {
		t.Fatal(err)
	}
	if err := paired.Pair(after); err != nil {
		t.Fatal(err)
	}
	paired.Hello()
}

func TestAnExpiredPairingCodeClosesItsWindowAtTheCloudRelay(t *testing.T) {
	t.Parallel()
	cloud, s, app := startPairingStack(t)
	qr := openWindow(t, app, app.SelectedProfile(), "pair")
	socket := holdSocket(t, cloud, qr)

	s.AwaitTimer(cloudlink.PairingExpiryTimer)
	s.Advance(cloudlink.PairingLifetime)

	expectLapsed(t, cloud, socket, qr)
}

func TestUsingAPairingCodeKeepsThePhoneAndDropsOtherHoldersOfIt(t *testing.T) {
	t.Parallel()
	cloud, app := startPairingHome(t)
	qr := openWindow(t, app, app.SelectedProfile(), "pair")
	other := holdSocket(t, cloud, qr)

	phone := testworld.NewPhone(t, cloud, "Test iPhone")
	socket, err := phone.DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	socket.Hello()

	expectLapsed(t, cloud, other, qr)

	socket.Send(map[string]any{"cmd": "ping"})
	if raw, err := socket.Next(); err != nil {
		t.Fatalf("the new phone was cut off once its window closed: %v", err)
	} else if !strings.Contains(string(raw), `"event"`) {
		t.Fatalf("the new phone's ping was answered with %s", raw)
	}
	if resumed, err := phone.Dial(qr); err != nil {
		t.Fatalf("the paired phone's later dial, with no token: %v", err)
	} else if err := resumed.Resume(qr); err != nil {
		t.Fatal(err)
	}
}

func TestEachProfileHasItsOwnPairingWindow(t *testing.T) {
	t.Parallel()
	cloud, s, app := startPairingStack(t)
	home := app.SelectedProfile()
	work := addProfile(t, app, "Work")
	workApp := s.AppOn(string(work.ID))
	homeQR := openWindow(t, app, home, "pair-home")
	workQR := openWindow(t, workApp, string(work.ID), "pair-work")
	homeHolder := holdSocket(t, cloud, homeQR)

	phone := testworld.NewPhone(t, cloud, "Work phone")
	workSocket, err := phone.DialToPair(workQR)
	if err != nil {
		t.Fatal(err)
	}
	if err := workSocket.Pair(workQR); err != nil {
		t.Fatal(err)
	}
	if welcome := workSocket.Hello(); welcome.Profile.ID != string(work.ID) {
		t.Fatalf("welcome = %+v, want profile %s", welcome, work.ID)
	}
	if _, err := testworld.NewPhone(t, cloud, "Latecomer").DialToPair(workQR); !errors.Is(err, testworld.ErrNotAdmitted) {
		t.Fatalf("dial with the used code = %v, want the Cloud Relay's 4403", err)
	}

	otherHolder := holdSocket(t, cloud, homeQR)
	workQR2 := openWindow(t, workApp, string(work.ID), "pair-work-2")
	workHolder := holdSocket(t, cloud, workQR2)
	cancelPairing(t, workApp, string(work.ID), "cancel-work")
	expectLapsed(t, cloud, workHolder, workQR2)

	workSocket.Send(map[string]any{"cmd": "ping"})
	if _, err := workSocket.Next(); err != nil {
		t.Fatalf("the paired phone was cut off when another window closed: %v", err)
	}
	cancelPairing(t, app, home, "cancel-home")
	expectLapsed(t, cloud, homeHolder, homeQR)
	if code := otherHolder.AwaitClosed(); code != cloudRelayRefused {
		t.Fatalf("the second holder closed with %d, want the Cloud Relay's %d", code, cloudRelayRefused)
	}
}

func TestAClientLeavingEndsOnlyThePairingCodesItStillHoldsAndKeepsPairedPhones(t *testing.T) {
	t.Parallel()
	cloud, s, leaving := startPairingStack(t)
	profile := leaving.SelectedProfile()
	work := addProfile(t, leaving, "Work")
	staying := s.App()
	leavingWork := s.AppOn(string(work.ID))
	stayingWork := s.AppOn(string(work.ID))

	replaced := openWindow(t, leaving, profile, "pair-replaced")
	replacedHolder := holdSocket(t, cloud, replaced)
	workQR := openWindow(t, leavingWork, string(work.ID), "pair-work")
	workHolder := holdSocket(t, cloud, workQR)
	kept := openWindow(t, staying, profile, "pair-kept")
	if code := replacedHolder.AwaitClosed(); code != cloudRelayRefused {
		t.Fatalf("the replaced code's socket closed with %d, want the Cloud Relay's %d", code, cloudRelayRefused)
	}

	leaving.Close()
	leavingWork.Close()
	expectLapsed(t, cloud, workHolder, workQR)

	phone := testworld.NewPhone(t, cloud, "Test iPhone")
	socket, err := phone.DialToPair(kept)
	if err != nil {
		t.Fatalf("the code another client holds closed with the client that left: %v", err)
	}
	if err := socket.Pair(kept); err != nil {
		t.Fatal(err)
	}
	socket.Hello()

	third := openWindow(t, stayingWork, string(work.ID), "pair-third")
	thirdHolder := holdSocket(t, cloud, third)
	staying.Close()
	stayingWork.Close()
	expectLapsed(t, cloud, thirdHolder, third)

	socket.Send(map[string]any{"cmd": "ping"})
	if _, err := socket.Next(); err != nil {
		t.Fatalf("the paired phone was cut off when the last client left: %v", err)
	}
	resumed, err := phone.Dial(kept)
	if err != nil {
		t.Fatalf("the paired phone's later dial, with no token: %v", err)
	}
	if err := resumed.Resume(kept); err != nil {
		t.Fatal(err)
	}

	back := s.App()
	listed := testworld.Request[protocol.PhonesUpdatedMessage](back, protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, nil)
	if len(listed.PairingCodes) != 0 {
		t.Fatalf("the app came back to live codes: %+v", listed.PairingCodes)
	}
	if _, paired := pairingOf(listed, phone.PhoneID()); !paired {
		t.Fatalf("the app came back without the paired phone: %+v", listed.Pairings)
	}
}
