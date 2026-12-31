package daemon_test

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"math"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/testworld"
)

func TestWSProfileGateBlocksCrossProfileAccess(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	appA := w.TrustedApp()
	homeID := appA.SelectedProfile()
	side := createProfile(appA, "Side")
	appB := w.TrustedApp(string(side.ID))

	deskB := viewProfile(t, w, string(side.ID)).profile.CurrentDesktopID
	sessB := w.Spawn(appB, fakeagent.Claude, w.Path("side-repo"))
	w.Launched(sessB)
	termB := protocol.TerminalID(appB.Terminal(sessB))

	autoDir := w.Path("side-auto")
	if err := os.MkdirAll(autoDir, 0o755); err != nil {
		t.Fatal(err)
	}
	autoYAML := "api_version: attn.dev/automations/v1alpha1\nname: Side Job\ntrigger: {type: scheduled, schedule: {cron: '0 9 * * *', time_zone: UTC}, catch_up: latest}\nlaunch: {driver: claude}\nlocation: {type: directory, path: " + strconv.Quote(autoDir) + "}\nprompt: Check status\n"
	applied := testworld.Request(appB, protocol.AutomationApplyMessage{
		Cmd: protocol.CmdAutomationApply, RequestID: protocol.Ptr("apply-b"), DefinitionYaml: autoYAML,
	}, protocol.EventAutomationApplyResult, func(m protocol.AutomationApplyResultMessage) bool {
		return protocol.Deref(m.RequestID) == "apply-b"
	})
	if !applied.Success || applied.Definition == nil {
		t.Fatalf("apply side automation: %s (%+v)", protocol.Deref(applied.Error), applied)
	}
	autoID := applied.Definition.ID

	repo := newRepo(t, "side-wt-repo")
	wtPath := createWorktree(t, appB, repo, "feat-side")
	wtSess := w.Spawn(appB, fakeagent.Claude, wtPath)
	w.Launched(wtSess)

	t.Run("per-profile setting rejects another profile_id", func(t *testing.T) {
		res := testworld.Request(appA, protocol.SetSettingMessage{
			Cmd: protocol.CmdSetSetting, RequestID: protocol.Ptr("set-side"),
			Key: "phone_push.roles", Value: "none", ProfileID: protocol.Ptr(protocol.ProfileRef(side.ID)),
		}, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
			return protocol.Deref(m.RequestID) == "set-side"
		})
		if protocol.Deref(res.Success) || protocol.Deref(res.Error) == "" {
			t.Fatalf("expected cross-profile set_setting refusal, got %+v", res)
		}
		gotB := testworld.Request(appB, protocol.GetSettingsMessage{
			Cmd: protocol.CmdGetSettings, RequestID: protocol.Ptr("get-side"),
		}, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
			return protocol.Deref(m.RequestID) == "get-side"
		})
		if gotB.Settings["phone_push.roles"] == "none" {
			t.Fatalf("side setting was mutated across profiles: %+v", gotB.Settings)
		}
	})

	t.Run("home_path_set rejects cross-profile automation and crew", func(t *testing.T) {
		res := testworld.Request(appA, protocol.HomePathSetMessage{
			Cmd: protocol.CmdHomePathSet, RequestID: "hp-auto",
			Record: "automation", ID: strconv.Itoa(autoID), Field: "location.path", Path: w.Path("hijack"),
		}, protocol.EventHomePathSetResult, func(m protocol.HomePathSetResultMessage) bool {
			return m.RequestID == "hp-auto"
		})
		if res.Success || protocol.Deref(res.Error) == "" {
			t.Fatalf("expected cross-profile home_path_set refusal, got %+v", res)
		}

		sideCrew := ""
		for _, m := range appB.Initial.Crew {
			if m.ProfileID == side.ID {
				sideCrew = m.ID
				break
			}
		}
		if sideCrew == "" {
			t.Fatal("expected side profile to have a chief crew member")
		}
		crewRes := testworld.Request(appA, protocol.HomePathSetMessage{
			Cmd: protocol.CmdHomePathSet, RequestID: "hp-crew",
			Record: "crew", ID: sideCrew, Field: "cwd", Path: w.Path("hijack-crew"),
		}, protocol.EventHomePathSetResult, func(m protocol.HomePathSetResultMessage) bool {
			return m.RequestID == "hp-crew"
		})
		if crewRes.Success || protocol.Deref(crewRes.Error) == "" {
			t.Fatalf("expected cross-profile crew home_path_set refusal, got %+v", crewRes)
		}
	})

	t.Run("launch_desktop_get and set stay within the client profile", func(t *testing.T) {
		all := testworld.Request(appA, protocol.LaunchDesktopGetMessage{
			Cmd: protocol.CmdLaunchDesktopGet, RequestID: "ld-all", Kind: protocol.LaunchDesktopKindCrew, ItemID: "",
		}, protocol.EventLaunchDesktopResult, func(m protocol.LaunchDesktopResultMessage) bool {
			return m.RequestID == "ld-all"
		})
		if !all.Success {
			t.Fatalf("launch_desktop_get: %+v", all)
		}
		for _, item := range all.Items {
			if string(item.ProfileID) != homeID {
				t.Errorf("launch_desktop_get leaked item from profile %s: %+v", item.ProfileID, item)
			}
		}
		for _, desktop := range all.Desktops {
			if string(desktop.ProfileID) != homeID {
				t.Errorf("launch_desktop_get leaked desktop from profile %s: %+v", desktop.ProfileID, desktop)
			}
		}

		crossGet := testworld.Request(appA, protocol.LaunchDesktopGetMessage{
			Cmd: protocol.CmdLaunchDesktopGet, RequestID: "ld-cross-get",
			Kind: protocol.LaunchDesktopKindAutomation, ItemID: strconv.Itoa(autoID),
		}, protocol.EventLaunchDesktopResult, func(m protocol.LaunchDesktopResultMessage) bool {
			return m.RequestID == "ld-cross-get"
		})
		if crossGet.Success || protocol.Deref(crossGet.Error) == "" {
			t.Fatalf("expected cross-profile launch_desktop_get refusal, got %+v", crossGet)
		}

		crossSet := testworld.Request(appA, protocol.LaunchDesktopSetMessage{
			Cmd: protocol.CmdLaunchDesktopSet, RequestID: "ld-cross-set",
			Kind: protocol.LaunchDesktopKindAutomation, ItemID: strconv.Itoa(autoID),
			Setting: &protocol.LaunchDesktopSetting{DesktopID: protocol.Ptr(deskB)},
		}, protocol.EventLaunchDesktopResult, func(m protocol.LaunchDesktopResultMessage) bool {
			return m.RequestID == "ld-cross-set"
		})
		if crossSet.Success || protocol.Deref(crossSet.Error) == "" {
			t.Fatalf("expected cross-profile launch_desktop_set refusal, got %+v", crossSet)
		}
	})

	t.Run("desktop commands reject cross-profile profile_id and desktop_id", func(t *testing.T) {
		if res := profileRequest(appA, protocol.DesktopCreateMessage{
			Cmd: protocol.CmdDesktopCreate, RequestID: "d-create", ProfileID: protocol.ProfileRef(side.ID),
		}, "d-create"); res.Success || protocol.Deref(res.ErrorCode) != protocol.ProfileErrorCodeCrossProfile {
			t.Fatalf("desktop_create cross-profile: %+v", res)
		}
		if res := profileRequest(appA, protocol.DesktopRenameMessage{
			Cmd: protocol.CmdDesktopRename, RequestID: "d-rename", DesktopID: deskB, Name: "Hijacked",
		}, "d-rename"); res.Success || protocol.Deref(res.ErrorCode) != protocol.ProfileErrorCodeCrossProfile {
			t.Fatalf("desktop_rename cross-profile: %+v", res)
		}
		if res := profileRequest(appA, protocol.DesktopCloseMessage{
			Cmd: protocol.CmdDesktopClose, RequestID: "d-close", DesktopID: deskB, ExpectedRevision: 1,
		}, "d-close"); res.Success || protocol.Deref(res.ErrorCode) != protocol.ProfileErrorCodeCrossProfile {
			t.Fatalf("desktop_close cross-profile: %+v", res)
		}
		if res := profileRequest(appA, protocol.DesktopDockTileMessage{
			Cmd: protocol.CmdDesktopDockTile, RequestID: "d-dock", DesktopID: deskB,
			TileID: "tile-x", TileKind: "browser", Edge: protocol.LayoutDockEdgeRight,
		}, "d-dock"); res.Success || protocol.Deref(res.ErrorCode) != protocol.ProfileErrorCodeCrossProfile {
			t.Fatalf("desktop_dock_tile cross-profile: %+v", res)
		}
	})

	t.Run("session and terminal commands reject cross-profile targets", func(t *testing.T) {
		rename := testworld.Request(appA, protocol.RenameSessionMessage{
			Cmd: protocol.CmdRenameSession, RequestID: protocol.Ptr("ren-b"), SessionID: protocol.SessionID(sessB), Label: "Hijacked",
		}, protocol.EventRenameResult, func(m protocol.RenameResultMessage) bool {
			return string(m.ID) == sessB
		})
		if rename.Success || protocol.Deref(rename.Error) == "" {
			t.Fatalf("rename_session cross-profile: %+v", rename)
		}

		prio := testworld.Request(appA, protocol.SetSessionPriorityMessage{
			Cmd: protocol.CmdSetSessionPriority, RequestID: protocol.Ptr("prio-b"), SessionID: protocol.SessionID(sessB), Priority: true,
		}, protocol.EventCommandOutcome, func(m protocol.CommandOutcomeEvent) bool {
			return m.RequestID == "prio-b"
		})
		if prio.Outcome != protocol.CommandOutcomeRefused {
			t.Fatalf("set_session_priority cross-profile: %+v", prio)
		}

		settle := testworld.Request(appA, protocol.SettleTurnMessage{
			Cmd: protocol.CmdSettleTurn, RequestID: protocol.Ptr("settle-b"), SessionID: protocol.SessionID(sessB),
		}, protocol.EventCommandOutcome, func(m protocol.CommandOutcomeEvent) bool {
			return m.RequestID == "settle-b"
		})
		if settle.Outcome != protocol.CommandOutcomeRefused {
			t.Fatalf("settle_turn cross-profile: %+v", settle)
		}

		capRes := testworld.Request(appA, protocol.SetSessionContextWindowCapMessage{
			Cmd: protocol.CmdSetSessionContextWindowCap, SessionID: protocol.SessionID(sessB), Cap: 100000,
		}, protocol.EventSessionContextWindowCapResult, func(m protocol.SessionContextWindowCapResultMessage) bool {
			return string(m.SessionID) == sessB
		})
		if capRes.Success || protocol.Deref(capRes.Error) == "" {
			t.Fatalf("set_session_context_window_cap cross-profile: %+v", capRes)
		}

		show := testworld.Request(appA, protocol.SessionShowMessage{
			Cmd: protocol.CmdSessionShow, RequestID: protocol.Ptr("show-b"), SessionID: protocol.SessionID(sessB),
		}, protocol.EventSessionShowResult, func(m protocol.SessionShowResultMessage) bool {
			return m.RequestID == "show-b"
		})
		if show.Success || show.Entry != nil {
			t.Fatalf("session_show cross-profile: %+v", show)
		}

		listDefault := testworld.Request(appA, protocol.SessionListMessage{
			Cmd: protocol.CmdSessionList, RequestID: protocol.Ptr("list-default"), All: protocol.Ptr(true),
		}, protocol.EventSessionListResult, func(m protocol.SessionListResultMessage) bool {
			return m.RequestID == "list-default"
		})
		if !listDefault.Success || listDefault.Result == nil {
			t.Fatalf("session_list default: %+v", listDefault)
		}
		for _, entry := range listDefault.Result.Entries {
			if string(entry.ID) == sessB {
				t.Fatalf("session_list without profile_id leaked Profile B session %s", sessB)
			}
		}

		msgs := testworld.Request(appA, protocol.SessionMessagesGetMessage{
			Cmd: protocol.CmdSessionMessagesGet, RequestID: "msgs-b", SessionID: protocol.SessionID(sessB),
		}, protocol.EventSessionMessagesGetResult, func(m protocol.SessionMessagesGetResultMessage) bool {
			return m.RequestID == "msgs-b"
		})
		if msgs.Success || protocol.Deref(msgs.Error) == "" {
			t.Fatalf("session_messages_get cross-profile: %+v", msgs)
		}

		if saved := keepDraft(appA, annotationsDraft(sessB, 1, []protocol.SessionAnnotation{}, "not yours")); saved.Success || protocol.Deref(saved.Error) == "" {
			t.Fatalf("draft_save of another profile's annotations: %+v", saved)
		}

		unreg := testworld.Request(appA, protocol.UnregisterMessage{
			Cmd: protocol.CmdUnregister, RequestID: protocol.Ptr("unreg-b"), ID: protocol.SessionID(sessB),
		}, protocol.EventSessionCloseResult, func(m protocol.SessionCloseResultMessage) bool {
			return string(m.SessionID) == sessB
		})
		if unreg.Accepted || protocol.Deref(unreg.Error) == "" {
			t.Fatalf("unregister cross-profile: %+v", unreg)
		}

		attach := testworld.Request(appA, protocol.AttachSessionMessage{
			Cmd: protocol.CmdAttachSession, ID: termB,
		}, protocol.EventAttachResult, func(m protocol.AttachResultMessage) bool {
			return m.ID == termB
		})
		if attach.Success || protocol.Deref(attach.Error) == "" {
			t.Fatalf("attach_session cross-profile: %+v", attach)
		}

		snap := testworld.Request(appA, protocol.GetScreenSnapshotMessage{
			Cmd: protocol.CmdGetScreenSnapshot, ID: termB,
		}, protocol.EventGetScreenSnapshotResult, func(m protocol.GetScreenSnapshotResultMessage) bool {
			return m.ID == termB
		})
		if snap.Success || protocol.Deref(snap.Error) == "" {
			t.Fatalf("get_screen_snapshot cross-profile: %+v", snap)
		}

		kitty := testworld.Request(appA, protocol.GetKittyImageMessage{
			Cmd: protocol.CmdGetKittyImage, ID: termB, ImageID: 1,
		}, protocol.EventKittyImageResult, func(m protocol.KittyImageResultMessage) bool {
			return m.ID == termB
		})
		if kitty.Success || protocol.Deref(kitty.Error) == "" {
			t.Fatalf("get_kitty_image cross-profile: %+v", kitty)
		}

		readText := testworld.Request(appA, protocol.TerminalReadTextMessage{
			Cmd: protocol.CmdTerminalReadText, RequestID: protocol.Ptr("read-b"), TerminalID: termB,
		}, protocol.EventTerminalReadTextResult, func(m protocol.TerminalReadTextResultMessage) bool {
			return m.RequestID == "read-b"
		})
		if readText.Success || protocol.Deref(readText.Error) == "" {
			t.Fatalf("terminal_read_text cross-profile: %+v", readText)
		}
	})

	t.Run("crew, automation, module, surface, and worktree_keep reject cross-profile requests", func(t *testing.T) {
		crewRes := testworld.Request(appA, protocol.CrewCharterGetMessage{
			Cmd: protocol.CmdCrewCharterGet, RequestID: protocol.Ptr("crew-b"),
			ProfileID: protocol.Ptr(protocol.ProfileRef(side.ID)), Member: "chief",
		}, protocol.EventCrewCharterGetResult, func(m protocol.CrewCharterGetResultMessage) bool {
			return m.RequestID == "crew-b"
		})
		if crewRes.Success || protocol.Deref(crewRes.Error) == "" {
			t.Fatalf("crew_charter_get cross-profile: %+v", crewRes)
		}

		autoRes := testworld.Request(appA, protocol.AutomationDefinitionGetMessage{
			Cmd: protocol.CmdAutomationDefinitionGet, RequestID: protocol.Ptr("auto-b"), DefinitionID: autoID,
		}, protocol.EventAutomationDefinitionResult, func(m protocol.AutomationDefinitionResultMessage) bool {
			return protocol.Deref(m.RequestID) == "auto-b"
		})
		if autoRes.Success || autoRes.Definition != nil {
			t.Fatalf("automation_definition_get cross-profile: %+v", autoRes)
		}

		modRes := testworld.Request(appA, protocol.RunModuleCommandMessage{
			Cmd: protocol.CmdRunModuleCommand, RequestID: protocol.Ptr("mod-b"),
			ProfileID: protocol.ProfileRef(side.ID), Module: "sessions", Command: "noop",
		}, protocol.EventRunModuleCommandResult, func(m protocol.RunModuleCommandResultEvent) bool {
			return protocol.Deref(m.RequestID) == "mod-b"
		})
		if modRes.Success || protocol.Deref(modRes.Error) == "" {
			t.Fatalf("run_module_command cross-profile: %+v", modRes)
		}

		surfRes := testworld.Request(appA, protocol.SurfaceActionMessage{
			Cmd: protocol.CmdSurfaceAction, RequestID: protocol.Ptr("surf-b"),
			ProfileID: side.ID, Surface: "s", NodeID: "n", Action: "click", RunID: "r",
		}, protocol.EventSurfaceActionResult, func(m protocol.SurfaceActionResultEvent) bool {
			return protocol.Deref(m.RequestID) == "surf-b"
		})
		if surfRes.Success || protocol.Deref(surfRes.Error) == "" {
			t.Fatalf("surface_action cross-profile: %+v", surfRes)
		}

		keepRes := testworld.Request(appA, protocol.WorktreeKeepMessage{
			Cmd: protocol.CmdWorktreeKeep, RequestID: protocol.Ptr("wt-keep-b"), Path: wtPath, Keep: true,
		}, protocol.EventWorktreeKeepResult, func(m protocol.WebSocketEvent) bool {
			return protocol.Deref(m.RequestID) == "wt-keep-b"
		})
		if protocol.Deref(keepRes.Success) || protocol.Deref(keepRes.Error) == "" {
			t.Fatalf("worktree_keep cross-profile: %+v", keepRes)
		}
	})
}

func TestPhonePairingsQRCodesAndPushBellsAreIsolatedPerProfile(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	appA := w.TrustedApp()
	homeID := appA.SelectedProfile()
	setSetting(t, appA, "phone_access_enabled", "true")
	testworld.Await(appA, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})

	side := createProfile(appA, "Side")
	appB := w.TrustedApp(string(side.ID))
	sessB := w.Spawn(appB, fakeagent.Claude, w.Path("side-phone-repo"))
	w.Launched(sessB)

	markA := len(appA.Log())
	markB := len(appB.Log())
	begun := beginPhonePairing(appB, string(side.ID))
	if !begun.Success || begun.PairingCode == nil {
		t.Fatalf("phone_pair_begin on side: %+v", begun)
	}
	testworld.AwaitSince(appB, markB, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return len(m.PairingCodes) == 1 && m.PairingCodes[0].ProfileID == side.ID
	})

	gotA := testworld.Request(appA, protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})
	if len(gotA.PairingCodes) != 0 || len(gotA.Pairings) != 0 {
		t.Fatalf("profile A saw side profile's QR code or pairings: %+v", gotA)
	}
	for _, raw := range appA.Log()[markA:] {
		var snap protocol.PhonesUpdatedMessage
		if err := json.Unmarshal(raw, &snap); err == nil && snap.Event == protocol.EventPhonesUpdated {
			if len(snap.PairingCodes) != 0 || len(snap.Pairings) != 0 {
				t.Fatalf("profile A received broadcast of side profile's phones: %+v", snap)
			}
		}
	}

	markPairB := len(appB.Log())
	qr := testworld.ParsePhoneQR(t, begun.PairingCode.Qr)
	phone := testworld.NewPhone(t, w.cloud, "Side Phone")
	sock, err := phone.DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { sock.Close() })
	if err := sock.Pair(qr); err != nil {
		t.Fatal(err)
	}
	sock.Hello()
	testworld.AwaitSince(appB, markPairB, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return len(m.Pairings) == 1 && m.Pairings[0].ProfileID == side.ID
	})

	afterPairA := testworld.Request(appA, protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})
	if len(afterPairA.Pairings) != 0 {
		t.Fatalf("profile A saw side profile's paired phone: %+v", afterPairA.Pairings)
	}

	if res := beginPhonePairing(appA, string(side.ID)); res.Success || protocol.Deref(res.Error) == "" {
		t.Fatalf("profile A began pairing for side: %+v", res)
	}
	cancelRes := testworld.Request(appA, protocol.PhonePairCancelMessage{
		Cmd: protocol.CmdPhonePairCancel, RequestID: "cancel-side", ProfileID: side.ID,
	}, protocol.EventPhonePairCancelResult, func(m protocol.PhonePairCancelResultMessage) bool {
		return m.RequestID == "cancel-side"
	})
	if cancelRes.Success || protocol.Deref(cancelRes.Error) == "" {
		t.Fatalf("profile A cancelled pairing for side: %+v", cancelRes)
	}
	noneLevel := protocol.PhonePushLevelNone
	prefsRes := testworld.Request(appA, protocol.PhonePairingPushPrefsSetMessage{
		Cmd: protocol.CmdPhonePairingPushPrefsSet, RequestID: "prefs-side",
		DeviceID: phone.PhoneID(), ProfileID: side.ID, DefaultLevel: &noneLevel,
	}, protocol.EventPhonePairingPushPrefsSetResult, func(m protocol.PhonePairingPushPrefsSetResultMessage) bool {
		return m.RequestID == "prefs-side"
	})
	if prefsRes.Success || protocol.Deref(prefsRes.Error) == "" {
		t.Fatalf("profile A modified push prefs for side: %+v", prefsRes)
	}
	revokeRes := testworld.Request(appA, protocol.PhonePairingRevokeMessage{
		Cmd: protocol.CmdPhonePairingRevoke, RequestID: "revoke-side",
		DeviceID: phone.PhoneID(), ProfileID: side.ID,
	}, protocol.EventPhonePairingRevokeResult, func(m protocol.PhonePairingRevokeResultMessage) bool {
		return m.RequestID == "revoke-side"
	})
	if revokeRes.Success || protocol.Deref(revokeRes.Error) == "" {
		t.Fatalf("profile A revoked pairing for side: %+v", revokeRes)
	}

	bellSet := testworld.Request(appA, protocol.SessionPushBellSetMessage{
		Cmd: protocol.CmdSessionPushBellSet, RequestID: "bell-set-side",
		SessionID: protocol.SessionID(sessB), Level: protocol.PhonePushLevelNone,
	}, protocol.EventSessionPushBellSetResult, func(m protocol.SessionPushBellSetResultMessage) bool {
		return m.RequestID == "bell-set-side"
	})
	if bellSet.Success || protocol.Deref(bellSet.Error) == "" {
		t.Fatalf("profile A set session push bell for side: %+v", bellSet)
	}
	bellClear := testworld.Request(appA, protocol.SessionPushBellClearMessage{
		Cmd: protocol.CmdSessionPushBellClear, RequestID: "bell-clear-side",
		SessionID: protocol.SessionID(sessB),
	}, protocol.EventSessionPushBellClearResult, func(m protocol.SessionPushBellClearResultMessage) bool {
		return m.RequestID == "bell-clear-side"
	})
	if bellClear.Success || protocol.Deref(bellClear.Error) == "" {
		t.Fatalf("profile A cleared session push bell for side: %+v", bellClear)
	}

	beforeSwitch := len(appA.Log())
	selectProfile(appA, string(side.ID))
	switchedPhones := testworld.AwaitSince(appA, beforeSwitch, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return len(m.Pairings) == 1 && m.Pairings[0].ProfileID == side.ID
	})
	if switchedPhones.Pairings[0].DeviceID != phone.PhoneID() {
		t.Fatalf("switching to side did not push side's phone snapshot: %+v", switchedPhones)
	}

	beforeBack := len(appA.Log())
	selectProfile(appA, homeID)
	testworld.AwaitSince(appA, beforeBack, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return len(m.Pairings) == 0 && len(m.PairingCodes) == 0
	})
}

func TestAClientThatChangesItsProfileIsShownTheCrewOfTheNewOne(t *testing.T) {
	w := newCrewWorld(t)
	app := w.App()
	home := app.SelectedProfile()
	other := createProfile(app, "Other").ID
	for _, want := range []struct {
		profile string
		keel    bool
	}{{string(other), false}, {home, true}} {
		mark := len(app.Log())
		selectProfile(app, want.profile)
		testworld.AwaitSince(app, mark, protocol.EventCrewUpdated, func(shown protocol.CrewUpdatedMessage) bool {
			return want.keel == slices.ContainsFunc(shown.Members, func(m protocol.CrewMember) bool { return m.ID == "keel" })
		})
	}
}

func TestAClientWhoseProfileIsDeletedWhileItsFirstScreenIsBuiltStartsOnTheProfileThatIsLeft(t *testing.T) {
	w := newWorld(t)
	deleter := w.App()
	left := deleter.SelectedProfile()
	plantSeedAs(t, w.Client(), "", "In the profile that is left")
	doomed := createProfile(deleter, "Doomed")
	selectProfile(deleter, string(doomed.ID))
	built := w.PauseAt(pausepoint.DaemonInitialStateBuilt)
	starting := w.ConnectApp()
	built.Await()
	deleter.Send(protocol.ProfileDeleteMessage{Cmd: protocol.CmdProfileDelete, RequestID: "delete-doomed", ProfileID: doomed.ID, ExpectedRevision: doomed.Revision})
	testworld.Await(starting, protocol.EventProfileArrangementChanged, func(m protocol.ProfileArrangementChangedMessage) bool { return string(m.Profile.ID) == left })
	built.Release()

	screen := testworld.Await[protocol.InitialStateMessage](starting, protocol.EventInitialState, nil)
	if selected := protocol.Deref(screen.SelectedProfileID); string(selected) != left || protocol.Deref(screen.SeedsTotal) != 1 {
		t.Errorf("the first screen shows profile %q with %d seeds, want %q, which is left, with its one", selected, protocol.Deref(screen.SeedsTotal), left)
	}
}

func TestProfileSwitchSendsBotsAndHomePathsSnapshots(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	homeID := app.SelectedProfile()
	turnBotsOn(t, app)
	side := createProfile(app, "Side")
	appSide := w.AppOn(string(side.ID))

	reqID := uuid.NewString()
	botOutcome := testworld.Request(appSide, protocol.BotNewMessage{
		Cmd: protocol.CmdBotNew, RequestID: reqID, Name: "SideHelper",
	}, protocol.EventCommandOutcome, func(m protocol.CommandOutcomeEvent) bool {
		return m.RequestID == reqID
	})
	if botOutcome.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("create side bot: %s (%+v)", protocol.Deref(botOutcome.Reason), botOutcome)
	}

	missingCWD := filepath.Join(w.Path(), "will-vanish-side")
	if err := os.MkdirAll(missingCWD, 0o755); err != nil {
		t.Fatal(err)
	}
	crewSet := testworld.Request(appSide, protocol.CrewSetMessage{
		Cmd: protocol.CmdCrewSet, RequestID: protocol.Ptr("set-missing-cwd"),
		Member: "chief", Cwd: protocol.Ptr(missingCWD),
	}, protocol.EventCrewSetResult, func(m protocol.CrewSetResultMessage) bool {
		return m.RequestID == "set-missing-cwd"
	})
	if !crewSet.Success {
		t.Fatalf("set side chief cwd: %s (%+v)", protocol.Deref(crewSet.Error), crewSet)
	}
	if err := os.RemoveAll(missingCWD); err != nil {
		t.Fatal(err)
	}

	markToSide := len(app.Log())
	selectProfile(app, string(side.ID))
	botsSide := testworld.AwaitSince(app, markToSide, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool {
		return m.ProfileID == side.ID
	})
	if !slices.ContainsFunc(botsSide.Bots, func(b protocol.Bot) bool { return b.Name == "SideHelper" }) {
		t.Fatalf("switching to side did not send side's bot: %+v", botsSide)
	}
	pathsSide := testworld.AwaitSince(app, markToSide, protocol.EventHomePathsResult, func(m protocol.HomePathsResultMessage) bool {
		return slices.ContainsFunc(m.Paths, func(p protocol.HomePath) bool { return p.Path == missingCWD })
	})
	if len(pathsSide.Paths) == 0 {
		t.Fatalf("switching to side did not send side's home paths: %+v", pathsSide)
	}

	markToHome := len(app.Log())
	selectProfile(app, homeID)
	botsHome := testworld.AwaitSince(app, markToHome, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool {
		return string(m.ProfileID) == homeID
	})
	if len(botsHome.Bots) != 0 {
		t.Fatalf("switching back to home leaked side bots: %+v", botsHome)
	}
	pathsHome := testworld.AwaitSince(app, markToHome, protocol.EventHomePathsResult, func(m protocol.HomePathsResultMessage) bool {
		return !slices.ContainsFunc(m.Paths, func(p protocol.HomePath) bool { return p.Path == missingCWD })
	})
	if slices.ContainsFunc(pathsHome.Paths, func(p protocol.HomePath) bool { return p.Path == missingCWD }) {
		t.Fatalf("switching back to home leaked side home paths: %+v", pathsHome)
	}
}

func TestProfileBroadcastsAndInitialStateStayWithinTheirProfile(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	appA := w.App()
	homeID := appA.SelectedProfile()
	side := createProfile(appA, "Side")
	appB := w.AppOn(string(side.ID))

	sessA := w.Spawn(appA, fakeagent.Claude, w.Path("home-repo"))
	w.Launched(sessA)

	markA := appA.EventCount()

	sessB := w.Spawn(appB, fakeagent.Claude, w.Path("side-repo"))
	w.Launched(sessB)
	sessBClose := w.Spawn(appB, fakeagent.Claude, w.Path("side-close"))
	w.Launched(sessBClose)

	autoDir := w.Path("side-auto-bcast")
	if err := os.MkdirAll(autoDir, 0o755); err != nil {
		t.Fatal(err)
	}
	autoYAML := "api_version: attn.dev/automations/v1alpha1\nname: Side Broadcast Job\ntrigger: {type: scheduled, schedule: {cron: '0 9 * * *', time_zone: UTC}, catch_up: latest}\nlaunch: {driver: claude}\nlocation: {type: directory, path: " + strconv.Quote(autoDir) + "}\nprompt: Check status\n"
	applied := testworld.Request(appB, protocol.AutomationApplyMessage{
		Cmd: protocol.CmdAutomationApply, RequestID: protocol.Ptr("apply-bcast"), DefinitionYaml: autoYAML,
	}, protocol.EventAutomationApplyResult, func(m protocol.AutomationApplyResultMessage) bool {
		return protocol.Deref(m.RequestID) == "apply-bcast"
	})
	if !applied.Success || applied.Definition == nil {
		t.Fatalf("apply side automation: %+v", applied)
	}
	autoID := applied.Definition.ID
	testworld.Await(appB, protocol.EventAutomationsChanged, func(m protocol.AutomationsChangedMessage) bool {
		return slices.Contains(m.DefinitionIds, autoID)
	})

	crewRenamed := testworld.Request(appB, protocol.CrewRenameMessage{
		Cmd: protocol.CmdCrewRename, RequestID: protocol.Ptr("ren-chief"), Member: "chief", Name: "SideLead",
	}, protocol.EventCrewRenameResult, func(m protocol.CrewRenameResultMessage) bool {
		return m.RequestID == "ren-chief"
	})
	if !crewRenamed.Success {
		t.Fatalf("rename side chief: %+v", crewRenamed)
	}
	testworld.Await(appB, protocol.EventCrewUpdated, func(m protocol.CrewUpdatedMessage) bool {
		return slices.ContainsFunc(m.Members, func(c protocol.CrewMember) bool { return c.Name == "SideLead" })
	})

	closePane(appB, sessionPane{session: sessBClose})
	awaitClosed(appB, sessBClose)

	freshA := w.AppOn(homeID)
	for _, s := range freshA.Initial.Sessions {
		if string(s.ProfileID) != homeID {
			t.Errorf("initial_state for home leaked session %s from profile %s", s.ID, s.ProfileID)
		}
	}
	for _, m := range freshA.Initial.Crew {
		if string(m.ProfileID) != homeID {
			t.Errorf("initial_state for home leaked crew %s (%s) from profile %s", m.ID, m.Name, m.ProfileID)
		}
	}

	_ = testworld.Request(appA, protocol.GetSettingsMessage{
		Cmd: protocol.CmdGetSettings, RequestID: protocol.Ptr("sync-a"),
	}, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return protocol.Deref(m.RequestID) == "sync-a"
	})

	for _, raw := range appA.Log()[markA:] {
		var header struct {
			Event string `json:"event"`
		}
		if json.Unmarshal(raw, &header) != nil {
			continue
		}
		switch header.Event {
		case protocol.EventSessionRegistered, protocol.EventSessionStateChanged, protocol.EventSessionUnregistered:
			var ev protocol.WebSocketEvent
			if json.Unmarshal(raw, &ev) == nil && ev.Session != nil && string(ev.Session.ProfileID) != homeID {
				t.Errorf("appA received %s for foreign session %s (profile %s)", header.Event, ev.Session.ID, ev.Session.ProfileID)
			}
		case protocol.EventSessionClosed:
			var ev protocol.WebSocketEvent
			if json.Unmarshal(raw, &ev) == nil && ev.SessionLedgerEntry != nil && string(ev.SessionLedgerEntry.ProfileID) != homeID {
				t.Errorf("appA received session_closed for foreign session %s (profile %s)", ev.SessionLedgerEntry.ID, ev.SessionLedgerEntry.ProfileID)
			}
		case protocol.EventSessionsUpdated:
			var ev protocol.WebSocketEvent
			if json.Unmarshal(raw, &ev) == nil {
				for _, s := range ev.Sessions {
					if string(s.ProfileID) != homeID {
						t.Errorf("appA received sessions_updated with foreign session %s (profile %s)", s.ID, s.ProfileID)
					}
				}
			}
		case protocol.EventCrewUpdated:
			var ev protocol.CrewUpdatedMessage
			if json.Unmarshal(raw, &ev) == nil {
				for _, m := range ev.Members {
					if string(m.ProfileID) != homeID {
						t.Errorf("appA received crew_updated with foreign member %s (%s, profile %s)", m.ID, m.Name, m.ProfileID)
					}
				}
			}
		case protocol.EventAutomationsChanged:
			var ev protocol.AutomationsChangedMessage
			if json.Unmarshal(raw, &ev) == nil && slices.Contains(ev.DefinitionIds, autoID) {
				t.Errorf("appA received automations_changed for Side automation %d", autoID)
			}
		case protocol.EventSessionExited:
			var ev protocol.WebSocketEvent
			if json.Unmarshal(raw, &ev) == nil && (string(protocol.Deref(ev.SessionID)) == sessB || string(protocol.Deref(ev.SessionID)) == sessBClose) {
				t.Errorf("appA received session_exited for Side session %v", ev.SessionID)
			}
		}
	}

	switchMark := appA.EventCount()
	selectProfile(appA, string(side.ID))
	sessionsSnap := testworld.AwaitSince(appA, switchMark, protocol.EventSessionsUpdated, func(m protocol.SessionsUpdatedMessage) bool {
		return slices.ContainsFunc(m.Sessions, func(s protocol.Session) bool { return string(s.ID) == sessB })
	})
	for _, s := range sessionsSnap.Sessions {
		if s.ProfileID != side.ID {
			t.Errorf("sessions_updated after switching to Side leaked session %s from profile %s", s.ID, s.ProfileID)
		}
	}
	crewSnap := testworld.AwaitSince(appA, switchMark, protocol.EventCrewUpdated, func(m protocol.CrewUpdatedMessage) bool {
		return slices.ContainsFunc(m.Members, func(c protocol.CrewMember) bool { return c.Name == "SideLead" })
	})
	for _, m := range crewSnap.Members {
		if m.ProfileID != side.ID {
			t.Errorf("crew_updated after switching to Side leaked crew %s from profile %s", m.ID, m.ProfileID)
		}
	}
}

func TestProfileSwitchTearsDownAttachedPTYStream(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	homeID := app.SelectedProfile()
	side := createProfile(app, "Side")

	shellID := w.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), w.Path("shell"))
	termID := protocol.TerminalID(app.Terminal(shellID))
	app.TypeLine(shellID, "echo before-switch-marker")
	app.AwaitScreen(shellID, "before-switch-marker")

	selectProfile(app, string(side.ID))
	afterSwitch := app.EventCount()

	homeObserver := w.AppOn(homeID)
	homeObserver.TypeLine(shellID, "echo post-switch-secret-xyz")
	homeObserver.AwaitScreen(shellID, "post-switch-secret-xyz")

	_ = testworld.Request(app, protocol.GetSettingsMessage{
		Cmd: protocol.CmdGetSettings, RequestID: protocol.Ptr("sync-after-pty"),
	}, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return protocol.Deref(m.RequestID) == "sync-after-pty"
	})

	if bytes.Contains(app.Screen(shellID), []byte("post-switch-secret-xyz")) {
		t.Fatalf("after switching to Side, client still received binary PTY output from home terminal %s", termID)
	}
	for _, raw := range app.Log()[afterSwitch:] {
		var frame struct {
			Event string `json:"event"`
			ID    string `json:"id"`
		}
		if json.Unmarshal(raw, &frame) != nil {
			continue
		}
		if frame.ID == string(termID) && (frame.Event == protocol.EventPtyOutput || frame.Event == protocol.EventPtyResized || frame.Event == protocol.EventPtyDesync) {
			t.Errorf("after switching to Side, client still received %s for home terminal %s", frame.Event, termID)
		}
	}
}

func TestProfileSwitchDropsFsWatches(t *testing.T) {
	w := newFsWorld(t)
	app := pickerApp(w)
	homeID := app.SelectedProfile()
	side := createProfile(app, "Side")
	otherWatcher := pickerAppOn(w, homeID)

	watched := fsDir(t, "profile-watch")
	fsMustWatch(t, app, watched)
	fsMustWatch(t, otherWatcher, watched)

	fsWriteFile(t, filepath.Join(watched, "before.txt"), []byte("before"))
	fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
		return m.Root == watched && slices.Contains(m.Paths, "before.txt")
	})

	selectProfile(app, string(side.ID))
	afterSwitch := app.EventCount()

	fsWriteFile(t, filepath.Join(watched, "after-switch.txt"), []byte("after"))
	fsAwaitChanged(otherWatcher, func(m protocol.FsChangedMessage) bool {
		return m.Root == watched && slices.Contains(m.Paths, "after-switch.txt")
	})

	fsAskList(app, "", "")
	for _, raw := range app.Log()[afterSwitch:] {
		var changed protocol.FsChangedMessage
		if json.Unmarshal(raw, &changed) == nil && changed.Event == protocol.EventFsChanged && changed.Root == watched {
			t.Errorf("after switching to Side, client still received fs_changed for watched root %s: %+v", watched, changed.Paths)
		}
	}
}

func TestRecentLocationsStayIsolatedPerProfile(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	appA := w.App()
	side := createProfile(appA, "Side")
	appB := w.AppOn(string(side.ID))

	dirA := w.Path("home-only-location")
	dirB := w.Path("side-only-location")
	for _, dir := range []string{dirA, dirB} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}

	w.Launched(w.Spawn(appA, fakeagent.Claude, dirA))
	w.Launched(w.Spawn(appB, fakeagent.Claude, dirB))

	recentA := testworld.Request(appA, protocol.GetRecentLocationsMessage{
		Cmd: protocol.CmdGetRecentLocations, RequestID: protocol.Ptr("loc-a"),
	}, protocol.EventRecentLocationsResult, func(m protocol.RecentLocationsResultMessage) bool {
		return protocol.Deref(m.RequestID) == "loc-a"
	})
	if !recentA.Success {
		t.Fatalf("get_recent_locations for home: %+v", recentA)
	}
	canonA, _ := filepath.EvalSymlinks(dirA)
	canonB, _ := filepath.EvalSymlinks(dirB)
	hasA, hasB := false, false
	for _, loc := range recentA.RecentLocations {
		if loc.Path == canonA || loc.Path == dirA {
			hasA = true
		}
		if loc.Path == canonB || loc.Path == dirB {
			hasB = true
		}
	}
	if !hasA || hasB {
		t.Fatalf("home recent locations = %+v, want %s and not %s", recentA.RecentLocations, canonA, canonB)
	}

	recentB := testworld.Request(appB, protocol.GetRecentLocationsMessage{
		Cmd: protocol.CmdGetRecentLocations, RequestID: protocol.Ptr("loc-b"),
	}, protocol.EventRecentLocationsResult, func(m protocol.RecentLocationsResultMessage) bool {
		return protocol.Deref(m.RequestID) == "loc-b"
	})
	if !recentB.Success {
		t.Fatalf("get_recent_locations for side: %+v", recentB)
	}
	bHasA, bHasB := false, false
	for _, loc := range recentB.RecentLocations {
		if loc.Path == canonA || loc.Path == dirA {
			bHasA = true
		}
		if loc.Path == canonB || loc.Path == dirB {
			bHasB = true
		}
	}
	if bHasA || !bHasB {
		t.Fatalf("side recent locations = %+v, want %s and not %s", recentB.RecentLocations, canonB, canonA)
	}
}

func TestFailClosedWSBypassesRefuseCrossProfileAccess(t *testing.T) {
	inWorldAnsweringHeadlessTasks(t, []fakeagent.Harness{fakeagent.Claude}, func(t *testing.T, w *world) {
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			task.Fail("API Error: 529 overloaded")
		})
		appA := w.TrustedApp()
		side := createProfile(appA, "Side")
		appB := w.TrustedApp(string(side.ID))

		repo := newRepo(t, "bypass-wt-repo")
		wtPath := createWorktree(t, appB, repo, "feat-bypass")
		sessB := w.Spawn(appB, fakeagent.Claude, wtPath, func(m *protocol.SpawnSessionMessage) {
			m.InitialPrompt = protocol.Ptr("fix side task routing")
		})
		w.advance(0)
		w.advance(time.Minute)
		w.advance(2 * time.Minute)

		sideTasks := deadTasks(appB)
		if len(sideTasks) != 1 || sideTasks[0].Subject != sessB {
			t.Fatalf("side dead tasks = %+v; want 1 dead task for %s", sideTasks, sessB)
		}
		sideTaskID := sideTasks[0].ID

		if homeTasks := listTasks(appA); len(homeTasks) != 0 {
			t.Fatalf("home task_list leaked side profile tasks: %+v", homeTasks)
		}

		retryRes := testworld.Request(appA, protocol.TaskRetryMessage{
			Cmd: protocol.CmdTaskRetry, RequestID: protocol.Ptr("retry-side"), TaskID: sideTaskID,
		}, protocol.EventTaskRetryResult, func(m protocol.TaskRetryResultMessage) bool {
			return m.RequestID == "retry-side"
		})
		if retryRes.Success || protocol.Deref(retryRes.Error) == "" {
			t.Fatalf("task_retry cross-profile = %+v; want refusal", retryRes)
		}

		showSess := profileRequest(appA, protocol.DesktopShowSessionMessage{
			Cmd: protocol.CmdDesktopShowSession, RequestID: "show-sess-b", SessionID: protocol.SessionID(sessB),
		}, "show-sess-b")
		if showSess.Success || protocol.Deref(showSess.ErrorCode) != protocol.ProfileErrorCodeCrossProfile {
			t.Fatalf("desktop_show_session cross-profile = %+v; want cross_profile refusal", showSess)
		}

		viewB := viewProfile(t, w, string(side.ID))
		sideTileID := ""
		for _, desk := range viewB.desktops {
			if desk.ActivePaneID != "" {
				sideTileID = desk.ActivePaneID
				break
			}
		}
		if sideTileID == "" {
			t.Fatal("expected side profile desktop to contain a tile")
		}
		showTile := profileRequest(appA, protocol.DesktopShowLeafMessage{
			Cmd: protocol.CmdDesktopShowLeaf, RequestID: "show-tile-b", LeafID: sideTileID,
		}, "show-tile-b")
		if showTile.Success || protocol.Deref(showTile.ErrorCode) != protocol.ProfileErrorCodeCrossProfile {
			t.Fatalf("desktop_show_leaf cross-profile = %+v; want cross_profile refusal", showTile)
		}

		listForeign := testworld.Request(appA, protocol.SessionListMessage{
			Cmd: protocol.CmdSessionList, RequestID: protocol.Ptr("list-side"), ProfileID: protocol.Ptr(protocol.ProfileRef(side.ID)), All: protocol.Ptr(true),
		}, protocol.EventSessionListResult, func(m protocol.SessionListResultMessage) bool {
			return m.RequestID == "list-side"
		})
		if listForeign.Success || protocol.Deref(listForeign.Error) == "" {
			t.Fatalf("session_list explicit foreign profile_id = %+v; want refusal", listForeign)
		}

		routeRes := testworld.Request(appA, protocol.SetSessionRoutingMessage{
			Cmd: protocol.CmdSetSessionRouting, RequestID: "route-side", SessionID: protocol.SessionID(sessB),
			Routing: protocol.Ptr("local"),
		}, protocol.EventRoutingResult, func(m protocol.RoutingResultMessage) bool {
			return m.RequestID == "route-side"
		})
		if routeRes.Success || protocol.Deref(routeRes.Error) == "" {
			t.Fatalf("set_session_routing cross-profile = %+v; want refusal", routeRes)
		}

		wtListA := listWorktrees(appA, repo)
		if slices.Contains(worktreeCreatePaths(wtListA.Worktrees), wtPath) {
			t.Fatalf("home worktree_list leaked side active worktree %s: %+v", wtPath, wtListA.Worktrees)
		}
		previewA := testworld.Request(appA, protocol.WorktreeRemovalPreviewMessage{
			Cmd: protocol.CmdWorktreeRemovalPreview, RequestID: protocol.Ptr("prev-a"),
		}, protocol.EventWorktreeRemovalPreviewResult, func(m protocol.WorktreeRemovalPreviewResultEvent) bool {
			return protocol.Deref(m.RequestID) == "prev-a"
		})
		if !previewA.Success || previewA.WorktreeRemovalPreview == nil {
			t.Fatalf("worktree_removal_preview home = %+v", previewA)
		}
		for _, dec := range previewA.WorktreeRemovalPreview.Decisions {
			if dec.Path == wtPath {
				t.Fatalf("home worktree_removal_preview leaked side worktree %s", wtPath)
			}
		}

		delCross := deleteWorktreeAs(appA, wtPath, "")
		if delCross.Success || delCross.ReasonKind != "kept" {
			t.Fatalf("home delete_worktree on side worktree = %+v; want kept refusal", delCross)
		}

		if delOwner := deleteWorktreeAs(appB, wtPath, ""); !delOwner.Success {
			t.Fatalf("side delete_worktree = %+v", delOwner)
		}
		sweepA := testworld.Request(appA, protocol.WorktreeSweepLogMessage{
			Cmd: protocol.CmdWorktreeSweepLog, MainRepo: protocol.Ptr(repo), RequestID: protocol.Ptr("sweep-a"),
		}, protocol.EventWorktreeSweepLogResult, func(m protocol.WebSocketEvent) bool {
			return protocol.Deref(m.RequestID) == "sweep-a"
		})
		if !protocol.Deref(sweepA.Success) || sweepA.WorktreeSweepLogResult == nil {
			t.Fatalf("home worktree_sweep_log = %+v", sweepA)
		}
		for _, entry := range sweepA.WorktreeSweepLogResult.Entries {
			if entry.Path == wtPath {
				t.Fatalf("home worktree_sweep_log leaked side entry %+v", entry)
			}
		}
		if savedAt(listWorktrees(appA, repo), wtPath) != nil {
			t.Fatalf("home worktree_list leaked side saved worktree %s", wtPath)
		}
		if res := restoreWorktree(appA, wtPath); res.Success || res.ReasonKind != "unauthorized" {
			t.Fatalf("home worktree_restore on side worktree = %+v; want unauthorized", res)
		}
		if res := discardWorktree(appA, wtPath, ""); res.Success || res.ReasonKind != "unauthorized" {
			t.Fatalf("home worktree_discard on side worktree = %+v; want unauthorized", res)
		}
	})
}

func sendSocketRaw(t *testing.T, w *testworld.World, req any) protocol.Response {
	t.Helper()
	conn, err := w.DialUnix()
	if err != nil {
		t.Fatalf("dial unix: %v", err)
	}
	defer conn.Close()
	if err := json.NewEncoder(conn).Encode(req); err != nil {
		t.Fatalf("encode socket request: %v", err)
	}
	var resp protocol.Response
	if err := json.NewDecoder(conn).Decode(&resp); err != nil {
		t.Fatalf("decode socket response: %v", err)
	}
	return resp
}

func TestFailClosedUnixSocketCommandsRefuseCrossProfileAccess(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	appA := w.TrustedApp()
	side := createProfile(appA, "Side")
	appB := w.TrustedApp(string(side.ID))

	callerA := w.Spawn(appA, fakeagent.Claude, w.Path("sock-home-repo"))
	w.Launched(callerA)
	termA := protocol.TerminalID(appA.Terminal(callerA))

	repo := newRepo(t, "sock-side-wt")
	wtPath := createWorktree(t, appB, repo, "feat-sock-side")
	sessB := w.Spawn(appB, fakeagent.Claude, wtPath)
	w.Launched(sessB)

	askB, err := w.Client().AskOpen(protocol.SessionID(sessB), "", "Side question?", "Side", wtPath)
	if err != nil {
		t.Fatalf("open ask on side session: %v", err)
	}

	cliA := w.Client().WithCaller(termA)

	queried, err := cliA.Query("")
	if err != nil {
		t.Fatalf("cliA.Query: %v", err)
	}
	for _, s := range queried {
		if string(s.ID) == sessB {
			t.Fatalf("Unix-socket query leaked side session %s", sessB)
		}
	}

	listed, err := cliA.SessionList(client.SessionListOptions{All: true})
	if err != nil {
		t.Fatalf("cliA.SessionList: %v", err)
	}
	for _, e := range listed.Entries {
		if string(e.ID) == sessB {
			t.Fatalf("Unix-socket session_list leaked side session %s", sessB)
		}
	}
	if _, err := cliA.SessionList(client.SessionListOptions{ProfileID: string(side.ID), All: true}); err == nil {
		t.Fatal("Unix-socket session_list with explicit foreign profile_id succeeded; want refusal")
	}
	if _, err := cliA.SessionShow(protocol.SessionID(sessB)); err == nil {
		t.Fatal("Unix-socket session_show for foreign session succeeded; want refusal")
	}
	if err := cliA.SetSessionPriority(protocol.SessionID(sessB), true); err == nil {
		t.Fatal("Unix-socket set_session_priority for foreign session succeeded; want refusal")
	}
	if err := cliA.Unregister(protocol.SessionID(sessB)); err == nil {
		t.Fatal("Unix-socket unregister for foreign session succeeded; want refusal")
	}
	if _, err := cliA.AskAmend(protocol.SessionID(callerA), askB.ID, "hijacked", wtPath); err == nil {
		t.Fatal("Unix-socket ask_amend for foreign ask succeeded; want refusal")
	}
	if _, err := cliA.DocQuery(protocol.DocumentQuery{Namespace: "core/crew", Collection: "members"}); err == nil {
		t.Fatal("Unix-socket doc_query on core/crew succeeded; want refusal")
	}

	rawRename := sendSocketRaw(t, w.World, struct {
		protocol.RenameSessionMessage
		CallerID protocol.TerminalID `json:"caller_id"`
	}{
		RenameSessionMessage: protocol.RenameSessionMessage{Cmd: protocol.CmdRenameSession, SessionID: protocol.SessionID(sessB), Label: "Hijacked"},
		CallerID:             termA,
	})
	if rawRename.Ok {
		t.Fatalf("Unix-socket rename_session for foreign session succeeded: %+v", rawRename)
	}

	rawCrew := sendSocketRaw(t, w.World, struct {
		protocol.CrewCharterGetMessage
		CallerID protocol.TerminalID `json:"caller_id"`
	}{
		CrewCharterGetMessage: protocol.CrewCharterGetMessage{Cmd: protocol.CmdCrewCharterGet, ProfileID: protocol.Ptr(protocol.ProfileRef(side.ID)), Member: "chief"},
		CallerID:              termA,
	})
	if rawCrew.Ok {
		t.Fatalf("Unix-socket crew_charter_get for foreign profile succeeded: %+v", rawCrew)
	}

	seedB := plantSeedAs(t, w.Client(), sessB, "Side work")
	rawSeed := sendSocketRaw(t, w.World, struct {
		protocol.OpenSeedMessage
		CallerID protocol.TerminalID `json:"caller_id"`
	}{
		OpenSeedMessage: protocol.OpenSeedMessage{Cmd: protocol.CmdOpenSeed, SeedID: seedB},
		CallerID:        termA,
	})
	if rawSeed.Ok || protocol.Deref(rawSeed.Refusal) != protocol.RefusalNotFound {
		t.Fatalf("Unix-socket open_seed for a foreign seed = ok %t, refusal %q, error %q, want not_found", rawSeed.Ok, protocol.Deref(rawSeed.Refusal), protocol.Deref(rawSeed.Error))
	}

	wtListA, err := cliA.WorktreeList(repo, 0)
	if err != nil {
		t.Fatalf("cliA.WorktreeList: %v", err)
	}
	if slices.Contains(worktreeCreatePaths(wtListA.Worktrees), wtPath) {
		t.Fatalf("Unix-socket worktree_list leaked side worktree %s", wtPath)
	}
	if _, err := cliA.WorktreeKeep(wtPath, true); err == nil {
		t.Fatal("Unix-socket worktree_keep for foreign worktree succeeded; want refusal")
	}
	if err := cliA.DeleteWorktree(wtPath); err == nil {
		t.Fatal("Unix-socket delete_worktree for foreign worktree succeeded; want refusal")
	}
	previewA, err := cliA.WorktreeRemovalPreview()
	if err != nil {
		t.Fatalf("cliA.WorktreeRemovalPreview: %v", err)
	}
	for _, dec := range previewA.Decisions {
		if dec.Path == wtPath {
			t.Fatalf("Unix-socket worktree_removal_preview leaked side worktree %s", wtPath)
		}
	}

	if delOwner := deleteWorktreeAs(appB, wtPath, ""); !delOwner.Success {
		t.Fatalf("owner delete_worktree failed: %+v", delOwner)
	}
	sweepA, err := cliA.WorktreeSweepLog(repo, 0)
	if err != nil {
		t.Fatalf("cliA.WorktreeSweepLog: %v", err)
	}
	for _, entry := range sweepA.Entries {
		if entry.Path == wtPath {
			t.Fatalf("Unix-socket worktree_sweep_log leaked side entry %+v", entry)
		}
	}
	if err := cliA.WorktreeRestore(wtPath, ""); err == nil {
		t.Fatal("Unix-socket worktree_restore for foreign worktree succeeded; want refusal")
	}

	unknownResp := sendSocketRaw(t, w.World, map[string]any{"cmd": "unregistered_probe_command", "caller_id": termA})
	if unknownResp.Ok {
		t.Fatalf("unregistered Unix-socket command succeeded: %+v", unknownResp)
	}
}

func TestWorktreeGitOperationAndTaskBroadcastsStayWithinOwningProfile(t *testing.T) {
	inWorldAnsweringHeadlessTasks(t, []fakeagent.Harness{fakeagent.Claude}, func(t *testing.T, w *world) {
		w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			task.Fail("API Error: 529 overloaded")
		})
		appA := w.TrustedApp()
		side := createProfile(appA, "Side")
		appB := w.TrustedApp(string(side.ID))
		w.advance(0)

		repo := newRepo(t, "bcast-side-repo")
		wtPath := createWorktree(t, appB, repo, "feat-bcast")
		sessB := w.Spawn(appB, fakeagent.Claude, wtPath, func(m *protocol.SpawnSessionMessage) {
			m.InitialPrompt = protocol.Ptr("check isolated broadcasts")
		})

		markA := appA.EventCount()
		markB := appB.EventCount()

		w.advance(0)
		w.advance(time.Minute)
		w.advance(2 * time.Minute)
		testworld.AwaitSince(appB, markB, protocol.EventTasksChanged, func(protocol.TasksChangedMessage) bool { return true })

		refreshWorktrees(t, w.Client())
		w.advance(0)
		testworld.AwaitSince(appB, markB, protocol.EventWorktreeStateChanged, func(ev protocol.WebSocketEvent) bool {
			return slices.ContainsFunc(ev.Worktrees, func(wt protocol.Worktree) bool { return wt.Path == wtPath })
		})

		if del := deleteWorktreeAs(appB, wtPath, ""); !del.Success {
			t.Fatalf("side delete worktree failed: %+v", del)
		}
		testworld.AwaitSince(appB, markB, protocol.EventWorktreeSwept, func(ev protocol.WebSocketEvent) bool {
			return ev.SweepEntry != nil && ev.SweepEntry.Path == wtPath
		})
		testworld.AwaitSince(appB, markB, protocol.EventGitOperationFinished, func(ev protocol.WebSocketEvent) bool {
			return ev.Operation != nil && protocol.Deref(ev.Operation.Path) == wtPath
		})

		_ = testworld.Request(appA, protocol.GetSettingsMessage{
			Cmd: protocol.CmdGetSettings, RequestID: protocol.Ptr("sync-bcast-a"),
		}, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
			return protocol.Deref(m.RequestID) == "sync-bcast-a"
		})

		for _, raw := range appA.Log()[markA:] {
			var header struct {
				Event string `json:"event"`
			}
			if json.Unmarshal(raw, &header) != nil {
				continue
			}
			switch header.Event {
			case protocol.EventWorktreeStateChanged:
				var ev protocol.WebSocketEvent
				if json.Unmarshal(raw, &ev) == nil {
					for _, wt := range ev.Worktrees {
						if wt.Path == wtPath {
							t.Errorf("appA received worktree_state_changed for side worktree %s", wtPath)
						}
					}
				}
			case protocol.EventWorktreeSwept:
				var ev protocol.WebSocketEvent
				if json.Unmarshal(raw, &ev) == nil && ev.SweepEntry != nil && ev.SweepEntry.Path == wtPath {
					t.Errorf("appA received worktree_swept for side worktree %s", wtPath)
				}
			case protocol.EventGitOperationStarted, protocol.EventGitOperationFinished:
				var ev protocol.WebSocketEvent
				if json.Unmarshal(raw, &ev) == nil && ev.Operation != nil && (protocol.Deref(ev.Operation.Path) == wtPath || protocol.Deref(ev.Operation.Path) == repo) {
					t.Errorf("appA received %s for side path %s", header.Event, protocol.Deref(ev.Operation.Path))
				}
			case protocol.EventTasksChanged:
				t.Errorf("appA received tasks_changed triggered by side profile session %s", sessB)
			}
		}
	})
}

func TestDeleteProfileCleansMachineDBDocstoreModulesAndChats(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	appA := w.TrustedApp()
	homeID := appA.SelectedProfile()
	side := createProfile(appA, "Side")
	appB := w.TrustedApp(string(side.ID))

	repo := newRepo(t, "del-cleanup-repo")
	wtA := createWorktree(t, appA, repo, "feat-home-keep")
	wtB := createWorktree(t, appB, repo, "feat-side-gone")
	wtShared := createWorktree(t, appA, repo, "feat-shared-transfer")
	sessA := w.Spawn(appA, fakeagent.Codex, wtA)
	w.Launched(sessA)
	sessB := w.Spawn(appB, fakeagent.Codex, wtB)
	w.Launched(sessB)
	sessSharedA := w.Spawn(appA, fakeagent.Codex, wtShared)
	w.Launched(sessSharedA)
	closePane(appA, sessionPane{session: sessSharedA})
	awaitClosed(appA, sessSharedA)
	sessSharedB := w.Spawn(appB, fakeagent.Codex, wtShared)
	w.Launched(sessSharedB)

	bedA := testworld.Request(appA, protocol.GardenBedSaveMessage{
		Cmd: protocol.CmdGardenBedSave, RequestID: "bed-a", Name: "Home Bed", Repos: []string{},
	}, protocol.EventGardenBedSaveResult, func(m protocol.GardenBedSaveResultMessage) bool { return m.RequestID == "bed-a" })
	if !bedA.Success || bedA.Bed == nil {
		t.Fatalf("create home bed: %+v (%s)", bedA, protocol.Deref(bedA.Error))
	}
	bedB := testworld.Request(appB, protocol.GardenBedSaveMessage{
		Cmd: protocol.CmdGardenBedSave, RequestID: "bed-b", Name: "Side Bed", Repos: []string{},
	}, protocol.EventGardenBedSaveResult, func(m protocol.GardenBedSaveResultMessage) bool { return m.RequestID == "bed-b" })
	if !bedB.Success || bedB.Bed == nil {
		t.Fatalf("create side bed: %+v (%s)", bedB, protocol.Deref(bedB.Error))
	}

	if delA := deleteWorktreeAs(appA, wtA, ""); !delA.Success {
		t.Fatalf("delete home worktree: %+v", delA)
	}
	if delB := deleteWorktreeAs(appB, wtB, ""); !delB.Success {
		t.Fatalf("delete side worktree: %+v", delB)
	}
	if delShared := deleteWorktreeAs(appB, wtShared, ""); !delShared.Success {
		t.Fatalf("delete shared worktree: %+v", delShared)
	}

	sideChiefID := ""
	for _, m := range appB.Initial.Crew {
		if m.ProfileID == side.ID && protocol.Deref(m.Chief) {
			sideChiefID = m.ID
			break
		}
	}
	homeChiefID := ""
	for _, m := range appA.Initial.Crew {
		if string(m.ProfileID) == homeID && protocol.Deref(m.Chief) {
			homeChiefID = m.ID
			break
		}
	}
	if sideChiefID == "" || homeChiefID == "" {
		t.Fatalf("expected chief crew members for both profiles: home=%q side=%q", homeChiefID, sideChiefID)
	}

	chatA, chatB := acpChat(t, w, appA, fakeagent.Codex, "for the home profile"), acpChat(t, w, appB, fakeagent.Codex, "for the side profile")
	idleRows(t, appA, chatA, 0)
	idleRows(t, appB, chatB, 0)
	removing := w.PauseAt(pausepoint.ChatAgentEnded)
	closeSessions(t, appB, chatB)
	awaitClosed(appB, chatB)
	removing.Await()
	isKept := func(chat string) bool {
		_, err := os.Stat(filepath.Join(w.Dir, "chat-sessions", chat+".db"))
		return err == nil
	}
	if !isKept(chatA) || !isKept(chatB) {
		t.Fatalf("attn keeps the home profile's chat: %t, the side profile's: %t, want both", isKept(chatA), isKept(chatB))
	}

	homeModDir := filepath.Join(w.Dir, "modules", homeID, "sample")
	sideModDir := filepath.Join(w.Dir, "modules", string(side.ID), "sample")
	homeAttDir := filepath.Join(w.Dir, "attachments", homeID)
	sideAttDir := filepath.Join(w.Dir, "attachments", string(side.ID))
	for _, dir := range []string{homeModDir, sideModDir, homeAttDir, sideAttDir} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(dir, "marker.txt"), []byte("ok"), 0o644); err != nil {
			t.Fatal(err)
		}
	}

	sideView := viewProfile(t, w, string(side.ID)).profile
	if deleted := profileRequest(appA, protocol.ProfileDeleteMessage{
		Cmd: protocol.CmdProfileDelete, RequestID: "del-side-full", ProfileID: side.ID, ExpectedRevision: sideView.Revision,
	}, "del-side-full"); !deleted.Success {
		t.Fatalf("profile_delete side failed: %+v", deleted)
	}

	mdb, err := sql.Open("sqlite3", filepath.Join(w.Dir, store.MachineDBFileName))
	if err != nil {
		t.Fatalf("open machine.db: %v", err)
	}
	defer mdb.Close()
	canonWtB, _ := filepath.EvalSymlinks(wtB)
	if canonWtB == "" {
		canonWtB = wtB
	}
	canonWtShared, _ := filepath.EvalSymlinks(wtShared)
	if canonWtShared == "" {
		canonWtShared = wtShared
	}
	var sharedOwner, exclusiveOwner string
	if err := mdb.QueryRow(`SELECT owner_profile FROM saved_checkouts WHERE path IN (?, ?)`, wtShared, canonWtShared).Scan(&sharedOwner); err != nil {
		t.Fatalf("shared saved_checkout missing after side delete: %v", err)
	}
	if sharedOwner != homeID {
		t.Errorf("shared saved_checkout owner_profile = %q, want transferred to surviving home %q", sharedOwner, homeID)
	}
	if err := mdb.QueryRow(`SELECT owner_profile FROM saved_checkouts WHERE path IN (?, ?)`, wtB, canonWtB).Scan(&exclusiveOwner); err != nil {
		t.Fatalf("exclusive saved_checkout missing after side delete: %v", err)
	}
	if exclusiveOwner != string(side.ID) {
		t.Errorf("exclusive saved_checkout owner_profile = %q, want archived under deleted %q", exclusiveOwner, side.ID)
	}
	afterListA := listWorktrees(appA, repo)
	if savedAt(afterListA, wtShared) == nil {
		t.Errorf("surviving home profile cannot see reassigned shared saved_checkout %s", wtShared)
	}
	if savedAt(afterListA, wtB) != nil {
		t.Errorf("surviving home profile leaked archived exclusive saved_checkout %s of deleted profile", wtB)
	}

	if isKept(chatB) {
		t.Error("attn still keeps the deleted profile's chat")
	}
	if !isKept(chatA) {
		t.Error("attn lost the surviving profile's chat")
	}
	removing.Release()

	for _, gone := range []string{filepath.Join(w.Dir, "modules", string(side.ID)), sideAttDir} {
		if _, err := os.Stat(gone); !os.IsNotExist(err) {
			t.Errorf("expected %s to be removed on profile delete, got err=%v", gone, err)
		}
	}
	for _, kept := range []string{filepath.Join(homeModDir, "marker.txt"), filepath.Join(homeAttDir, "marker.txt")} {
		if _, err := os.Stat(kept); err != nil {
			t.Errorf("expected surviving profile file %s to remain intact: %v", kept, err)
		}
	}

	hdb, err := sql.Open("sqlite3", filepath.Join(w.Dir, "home.db"))
	if err != nil {
		t.Fatalf("open home db: %v", err)
	}
	defer hdb.Close()
	var bedsColID int64
	if err := hdb.QueryRow(`SELECT id FROM document_collections WHERE namespace = 'core/garden' AND collection = 'beds'`).Scan(&bedsColID); err != nil {
		t.Fatalf("locate beds collection: %v", err)
	}
	bedsTable := "doc_" + strconv.FormatInt(bedsColID, 10)
	var sideBeds, homeBeds int
	if err := hdb.QueryRow(`SELECT COUNT(*) FROM `+bedsTable+` WHERE json_extract(body, '$.profile_id') = ?`, side.ID).Scan(&sideBeds); err != nil {
		t.Fatal(err)
	}
	if err := hdb.QueryRow(`SELECT COUNT(*) FROM `+bedsTable+` WHERE json_extract(body, '$.profile_id') = ?`, homeID).Scan(&homeBeds); err != nil {
		t.Fatal(err)
	}
	if sideBeds != 0 {
		t.Errorf("home.db %s still has %d bed(s) for deleted profile %s", bedsTable, sideBeds, side.ID)
	}
	if homeBeds != 1 {
		t.Errorf("home.db %s has %d bed(s) for surviving profile %s, want 1", bedsTable, homeBeds, homeID)
	}

	var crewColID int64
	if err := hdb.QueryRow(`SELECT id FROM document_collections WHERE namespace = 'core/crew' AND collection = 'members'`).Scan(&crewColID); err != nil {
		t.Fatalf("locate crew members collection: %v", err)
	}
	crewTable := "doc_" + strconv.FormatInt(crewColID, 10)
	var sideCrewDocs, homeCrewDocs int
	if err := hdb.QueryRow(`SELECT COUNT(*) FROM `+crewTable+` WHERE id = ?`, sideChiefID).Scan(&sideCrewDocs); err != nil {
		t.Fatal(err)
	}
	if err := hdb.QueryRow(`SELECT COUNT(*) FROM `+crewTable+` WHERE id = ?`, homeChiefID).Scan(&homeCrewDocs); err != nil {
		t.Fatal(err)
	}
	if sideCrewDocs != 0 {
		t.Errorf("home.db %s still has %d doc(s) for deleted profile chief %s", crewTable, sideCrewDocs, sideChiefID)
	}
	if homeCrewDocs != 1 {
		t.Errorf("home.db %s has %d doc(s) for surviving home chief %s, want 1", crewTable, homeCrewDocs, homeChiefID)
	}
}

func TestR1RegressionFailClosedSocketAndBroadcastIsolation(t *testing.T) {
	t.Run("codex_machine refused locally and open_markdown/open_sent_files/doc_collections/machine_processes/socket callerProfile stay isolated", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		appA := w.TrustedApp()
		homeID := appA.SelectedProfile()
		side := createProfile(appA, "Side")
		appB := w.TrustedApp(string(side.ID))

		sessA := w.Spawn(appA, fakeagent.Claude, w.Path("r1-home-repo"))
		w.Launched(sessA)
		termA := protocol.TerminalID(appA.Terminal(sessA))

		sessB := w.Spawn(appB, fakeagent.Claude, w.Path("r1-side-repo"))
		w.Launched(sessB)
		termB := protocol.TerminalID(appB.Terminal(sessB))

		selectProfile(appA, homeID)

		codexMachineResp := sendSocketRaw(t, w.World, struct {
			protocol.CodexMachineMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			CodexMachineMessage: protocol.CodexMachineMessage{
				Cmd:       protocol.CmdCodexMachine,
				Action:    protocol.CodexMachineActionStatus,
				ProfileID: side.ID,
			},
			CallerID: termA,
		})
		if codexMachineResp.Ok {
			t.Fatalf("local Unix-socket codex_machine succeeded; want refusal: %+v", codexMachineResp)
		}

		sideDoc := filepath.Join(w.Path("r1-side-repo"), "side-only-notes.md")
		if err := os.WriteFile(sideDoc, []byte("# Side Notes\n"), 0o644); err != nil {
			t.Fatal(err)
		}
		openMDResp := sendSocketRaw(t, w.World, struct {
			protocol.OpenMarkdownMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			OpenMarkdownMessage: protocol.OpenMarkdownMessage{
				Cmd:  protocol.CmdOpenMarkdown,
				Path: sideDoc,
			},
			CallerID: termB,
		})
		if !openMDResp.Ok {
			t.Fatalf("Profile B open_markdown without session_id failed: %+v", openMDResp)
		}
		sentResp := sendSocketRaw(t, w.World, struct {
			protocol.OpenSentFilesMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			OpenSentFilesMessage: protocol.OpenSentFilesMessage{
				Cmd:   protocol.CmdOpenSentFiles,
				Paths: []string{sideDoc},
			},
			CallerID: termB,
		})
		if !sentResp.Ok {
			t.Fatalf("Profile B open_sent_files without session_id failed: %+v", sentResp)
		}

		homeRecent := testworld.Request(appA, protocol.RecentFilesMessage{
			Cmd: protocol.CmdRecentFiles, RequestID: protocol.Ptr("rf-home"),
		}, protocol.EventRecentFilesResult, func(m protocol.RecentFilesResultMessage) bool {
			return m.RequestID == "rf-home"
		})
		if !homeRecent.Success {
			t.Fatalf("home recent_files failed: %+v", homeRecent)
		}
		canonSideDoc, _ := filepath.EvalSymlinks(sideDoc)
		for _, f := range homeRecent.Files {
			if f.Path == sideDoc || (canonSideDoc != "" && f.Path == canonSideDoc) {
				t.Errorf("MRU Profile A recent_files leaked Profile B file %s", f.Path)
			}
		}
		homeView := viewProfile(t, w, homeID)
		for _, desk := range homeView.desktops {
			raw, _ := json.Marshal(desk)
			if strings.Contains(string(raw), "side-only-notes.md") {
				t.Errorf("MRU Profile A desktop %s leaked Profile B markdown tile: %s", desk.ID, string(raw))
			}
		}

		endEachWindow(w, machinevitals.ProcessWindowTimer)
		endEachWindow(w, machinevitals.WindowTimer)
		w.awaitArmed(daemon.MachineLoadTimer)
		before := recordedLoad(t, appA, 0).NowMs
		procRes := testworld.Request(appA, protocol.MachineProcessesMessage{
			Cmd: protocol.CmdMachineProcesses, RequestID: protocol.Ptr("proc-home"),
			Host: "", Limit: 100, Sort: protocol.MachineProcessSortMemory,
		}, protocol.EventMachineProcessesResult, func(m protocol.MachineProcessesResultMessage) bool {
			return m.RequestID == "proc-home"
		})
		if !procRes.Success || procRes.Processes == nil {
			t.Fatalf("machine_processes failed: err=%q resp=%+v", protocol.Deref(procRes.Error), procRes)
		}
		for _, group := range procRes.Processes.Groups {
			if group.Owner != nil && protocol.Deref(group.Owner.ID) == sessB {
				t.Errorf("Profile A machine_processes leaked Profile B session owner: %+v", group.Owner)
			}
		}

		w.clock.Advance(10 * time.Second)
		w.awaitTimer(daemon.MachineLoadTimer)
		load := recordedLoad(t, appA, int(before))
		if len(sessionLoad(load, sessA).MemoryMb) != 1 {
			t.Errorf("Profile A machine_load has no reading of its own session %s: %+v", sessA, load)
		}
		if leaked := sessionLoad(load, sessB); leaked.Owner != nil {
			t.Errorf("Profile A machine_load leaked Profile B session owner: %+v", leaked.Owner)
		}

		charterB := sendSocketRaw(t, w.World, struct {
			protocol.CrewCharterGetMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			CrewCharterGetMessage: protocol.CrewCharterGetMessage{Cmd: protocol.CmdCrewCharterGet, Member: "chief"},
			CallerID:              termB,
		})
		if !charterB.Ok {
			t.Fatalf("Profile B crew_charter_get without profile_id failed (should bind to callerProfile): %+v", charterB)
		}
		if strings.Contains(protocol.Deref(charterB.Error), homeID) {
			t.Errorf("Profile B crew_charter_get error leaked home profile ID: %q", protocol.Deref(charterB.Error))
		}

		codexStatusB := sendSocketRaw(t, w.World, struct {
			protocol.CodexStatusMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			CodexStatusMessage: protocol.CodexStatusMessage{Cmd: protocol.CmdCodexStatus},
			CallerID:           termB,
		})
		if !codexStatusB.Ok || codexStatusB.CodexStatusResult == nil {
			t.Fatalf("Profile B codex_status without profile failed: %+v", codexStatusB)
		}
		if codexStatusB.CodexStatusResult.ProfileID != side.ID {
			t.Errorf("Profile B codex_status bound to %q, want %q", codexStatusB.CodexStatusResult.ProfileID, side.ID)
		}

		markA := appA.EventCount()
		unattachedRepo := newRepo(t, "r1-unattached-repo")
		unattachedWT := createWorktree(t, appB, unattachedRepo, "feat-unattached")
		refreshWorktrees(t, w.Client())
		_ = testworld.Request(appA, protocol.GetSettingsMessage{
			Cmd: protocol.CmdGetSettings, RequestID: protocol.Ptr("sync-unattached-a"),
		}, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
			return protocol.Deref(m.RequestID) == "sync-unattached-a"
		})
		for _, raw := range appA.Log()[markA:] {
			var header struct {
				Event string `json:"event"`
			}
			if json.Unmarshal(raw, &header) != nil {
				continue
			}
			switch header.Event {
			case protocol.EventWorktreeStateChanged:
				var ev protocol.WebSocketEvent
				if json.Unmarshal(raw, &ev) == nil {
					for _, wt := range ev.Worktrees {
						if wt.Path == unattachedWT {
							t.Errorf("appA received worktree_state_changed for unattached Profile B worktree %s", unattachedWT)
						}
					}
				}
			case protocol.EventGitOperationStarted, protocol.EventGitOperationFinished:
				var ev protocol.WebSocketEvent
				if json.Unmarshal(raw, &ev) == nil && ev.Operation != nil && (protocol.Deref(ev.Operation.Path) == unattachedWT || protocol.Deref(ev.Operation.Path) == unattachedRepo) {
					t.Errorf("appA received %s for unattached Profile B path %s", header.Event, protocol.Deref(ev.Operation.Path))
				}
			}
		}
	})

	t.Run("orphaned profile-owned task fails closed across profiles", func(t *testing.T) {
		inWorldAnsweringHeadlessTasks(t, []fakeagent.Harness{fakeagent.Claude}, func(t *testing.T, w *world) {
			w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
				task.Fail("API Error: 529 overloaded")
			})
			appA := w.TrustedApp()
			side := createProfile(appA, "Side")
			appB := w.TrustedApp(string(side.ID))

			sessB := w.Spawn(appB, fakeagent.Claude, w.Path("r1-orphan-task"), func(m *protocol.SpawnSessionMessage) {
				m.InitialPrompt = protocol.Ptr("orphan task check")
			})
			w.advance(0)
			w.advance(time.Minute)
			w.advance(2 * time.Minute)

			sideTasks := deadTasks(appB)
			if len(sideTasks) != 1 || sideTasks[0].Subject != sessB {
				t.Fatalf("side dead tasks = %+v; want 1 dead task for %s", sideTasks, sessB)
			}
			sideTaskID := sideTasks[0].ID

			markA := appA.EventCount()
			closePane(appB, sessionPane{session: sessB})
			awaitClosed(appB, sessB)
			w.advance(0)

			if homeTasks := listTasks(appA); len(homeTasks) != 0 {
				t.Fatalf("home task_list leaked orphaned side task after session close: %+v", homeTasks)
			}
			retryRes := testworld.Request(appA, protocol.TaskRetryMessage{
				Cmd: protocol.CmdTaskRetry, RequestID: protocol.Ptr("retry-orphan-side"), TaskID: sideTaskID,
			}, protocol.EventTaskRetryResult, func(m protocol.TaskRetryResultMessage) bool {
				return m.RequestID == "retry-orphan-side"
			})
			if retryRes.Success || protocol.Deref(retryRes.Error) == "" {
				t.Fatalf("home task_retry on orphaned side task succeeded: %+v", retryRes)
			}

			_ = testworld.Request(appA, protocol.GetSettingsMessage{
				Cmd: protocol.CmdGetSettings, RequestID: protocol.Ptr("sync-orphan-a"),
			}, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
				return protocol.Deref(m.RequestID) == "sync-orphan-a"
			})
			for _, raw := range appA.Log()[markA:] {
				var header struct {
					Event string `json:"event"`
				}
				if json.Unmarshal(raw, &header) == nil && header.Event == protocol.EventTasksChanged {
					t.Errorf("appA received tasks_changed for orphaned side task %s", sideTaskID)
				}
			}
		})
	})
}

func TestR2RegressionCallerProfileAndOutpostProcessRedaction(t *testing.T) {
	t.Run("socket callerProfile binds delegate_status, senders, and model logs/costs without leaking profiles", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		appA := w.TrustedApp()
		homeID := appA.SelectedProfile()
		side := createProfile(appA, "Side")
		appB := w.TrustedApp(string(side.ID))

		dirA := w.Path("r2-home-repo")
		dirB := w.Path("r2-side-repo")
		if err := os.MkdirAll(dirA, 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.MkdirAll(dirB, 0o755); err != nil {
			t.Fatal(err)
		}

		sessA := w.Spawn(appA, fakeagent.Claude, dirA)
		w.Launched(sessA)
		termA := protocol.TerminalID(appA.Terminal(sessA))

		sessB := w.Spawn(appB, fakeagent.Claude, dirB)
		w.Launched(sessB)
		termB := protocol.TerminalID(appB.Terminal(sessB))

		delA := sendSocketRaw(t, w.World, struct {
			protocol.DelegateMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			DelegateMessage: protocol.DelegateMessage{
				Cmd:        protocol.CmdDelegate,
				RequestID:  "r2-del-a",
				Cwd:        dirA,
				Agent:      protocol.Ptr(string(fakeagent.Claude)),
				Assignment: protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindNew, Brief: protocol.Ptr("home work")},
			},
			CallerID: termA,
		})
		if !delA.Ok || delA.DelegationOperation == nil {
			t.Fatalf("Profile A delegate failed: %+v", delA)
		}

		delB := sendSocketRaw(t, w.World, struct {
			protocol.DelegateMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			DelegateMessage: protocol.DelegateMessage{
				Cmd:        protocol.CmdDelegate,
				RequestID:  "r2-del-b",
				Cwd:        dirB,
				Agent:      protocol.Ptr(string(fakeagent.Claude)),
				Assignment: protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindNew, Brief: protocol.Ptr("side work")},
			},
			CallerID: termB,
		})
		if !delB.Ok || delB.DelegationOperation == nil {
			t.Fatalf("Profile B delegate failed: %+v", delB)
		}

		statusB := sendSocketRaw(t, w.World, struct {
			protocol.DelegateStatusMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			DelegateStatusMessage: protocol.DelegateStatusMessage{
				Cmd: protocol.CmdDelegateStatus,
				ID:  delB.DelegationOperation.OperationID,
			},
			CallerID: termB,
		})
		if !statusB.Ok || statusB.DelegationOperation == nil || statusB.DelegationOperation.OperationID != delB.DelegationOperation.OperationID {
			t.Fatalf("Profile B delegate_status omitting source_session_id/profile_id = %+v; want ok for %s", statusB, delB.DelegationOperation.OperationID)
		}

		crossStatus := sendSocketRaw(t, w.World, struct {
			protocol.DelegateStatusMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			DelegateStatusMessage: protocol.DelegateStatusMessage{
				Cmd: protocol.CmdDelegateStatus,
				ID:  delA.DelegationOperation.OperationID,
			},
			CallerID: termB,
		})
		if crossStatus.Ok {
			t.Fatalf("Profile B delegate_status read Profile A operation %s: %+v", delA.DelegationOperation.OperationID, crossStatus)
		}
		if strings.Contains(protocol.Deref(crossStatus.Error), homeID) {
			t.Errorf("Profile B cross-profile delegate_status error leaked home profile ID: %q", protocol.Deref(crossStatus.Error))
		}

		serverCallerB := protocol.TerminalID(harness.ServerCaller{
			Variable:     "CODEX_THREAD_ID",
			Scope:        string(side.ID),
			Conversation: "r2-unmapped-thread",
		}.Terminal())

		pairRes := sendSocketRaw(t, w.World, struct {
			protocol.SenderPairMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			SenderPairMessage: protocol.SenderPairMessage{Cmd: protocol.CmdSenderPair, Name: "from-server-scope"},
			CallerID:          serverCallerB,
		})
		if pairRes.Ok || !strings.Contains(protocol.Deref(pairRes.Error), "attn refuses those") {
			t.Fatalf("server-scoped sender_pair = %+v; want refusal containing 'attn refuses those'", pairRes)
		}

		senderListRes := sendSocketRaw(t, w.World, struct {
			protocol.SenderListMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			SenderListMessage: protocol.SenderListMessage{Cmd: protocol.CmdSenderList},
			CallerID:          serverCallerB,
		})
		if !senderListRes.Ok {
			t.Fatalf("server-scoped sender_list without profile_id failed: %+v", senderListRes)
		}

		senderUnpairRes := sendSocketRaw(t, w.World, struct {
			protocol.SenderUnpairMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			SenderUnpairMessage: protocol.SenderUnpairMessage{Cmd: protocol.CmdSenderUnpair, Sender: "no-such-sender"},
			CallerID:            serverCallerB,
		})
		if senderUnpairRes.Ok || !strings.Contains(protocol.Deref(senderUnpairRes.Error), "Side") || strings.Contains(protocol.Deref(senderUnpairRes.Error), homeID) {
			t.Fatalf("server-scoped sender_unpair without profile_id = %+v; want error scoped to Side without home profile ID", senderUnpairRes)
		}

		modelLogRes := sendSocketRaw(t, w.World, struct {
			protocol.ModelCallLogMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			ModelCallLogMessage: protocol.ModelCallLogMessage{Cmd: protocol.CmdModelCallLog},
			CallerID:            serverCallerB,
		})
		if !modelLogRes.Ok {
			t.Fatalf("server-scoped model_call_log without profile_id failed: %+v", modelLogRes)
		}

		modelCostsRes := sendSocketRaw(t, w.World, struct {
			protocol.ModelCostsMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			ModelCostsMessage: protocol.ModelCostsMessage{Cmd: protocol.CmdModelCosts, Days: 7},
			CallerID:          serverCallerB,
		})
		if !modelCostsRes.Ok || modelCostsRes.ModelCosts == nil {
			t.Fatalf("server-scoped model_costs without profile_id failed: %+v", modelCostsRes)
		}

		crossSenderList := sendSocketRaw(t, w.World, struct {
			protocol.SenderListMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			SenderListMessage: protocol.SenderListMessage{Cmd: protocol.CmdSenderList, ProfileID: protocol.Ptr(protocol.ProfileRef(homeID))},
			CallerID:          serverCallerB,
		})
		if crossSenderList.Ok {
			t.Fatalf("server-scoped sender_list targeting home profile succeeded: %+v", crossSenderList)
		}

		crossModelCosts := sendSocketRaw(t, w.World, struct {
			protocol.ModelCostsMessage
			CallerID protocol.TerminalID `json:"caller_id"`
		}{
			ModelCostsMessage: protocol.ModelCostsMessage{Cmd: protocol.CmdModelCosts, Days: 7, ProfileID: protocol.Ptr(protocol.ProfileRef(homeID))},
			CallerID:          serverCallerB,
		})
		if crossModelCosts.Ok {
			t.Fatalf("server-scoped model_costs targeting home profile succeeded: %+v", crossModelCosts)
		}
	})

	t.Run("local and remote outpost machine_processes fail closed on terminal owners and strip filter over bridge", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
		endEachWindow(w, machinevitals.ProcessWindowTimer)
		appA := w.TrustedApp()
		side := createProfile(appA, "Side")
		appB := w.TrustedApp(string(side.ID))

		sessA := w.Spawn(appA, fakeagent.Claude, w.Path("r2-outpost-home"))
		w.Launched(sessA)
		termA := appA.Terminal(sessA)
		sessB := w.Spawn(appB, fakeagent.Claude, w.Path("r2-outpost-side"))
		w.Launched(sessB)
		codexSideDir := w.Path("r2-codex-side")
		if err := os.MkdirAll(codexSideDir, 0o755); err != nil {
			t.Fatal(err)
		}
		w.SetCodexFolderTrust(codexSideDir, "trusted")
		codexB := w.Spawn(appB, fakeagent.Codex, codexSideDir)
		w.Launched(codexB)

		localAll := testworld.Request(appA, protocol.MachineProcessesMessage{
			Cmd:       protocol.CmdMachineProcesses,
			RequestID: protocol.Ptr("local-all-a"),
			Host:      "",
			Sort:      protocol.MachineProcessSortMemory,
			Limit:     100000,
		}, protocol.EventMachineProcessesResult, func(m protocol.MachineProcessesResultMessage) bool {
			return m.RequestID == "local-all-a"
		})
		if !localAll.Success || localAll.Processes == nil {
			t.Fatalf("local machine_processes failed: %+v", localAll)
		}
		for _, g := range localAll.Processes.Groups {
			if g.Owner != nil && g.Owner.Kind == protocol.MachineProcessOwnerKindTerminal {
				t.Errorf("local Profile A machine_processes leaked unowned/adapter terminal owner: %+v", g.Owner)
			}
			if g.Owner != nil && (protocol.Deref(g.Owner.ID) == string(sessB) || protocol.Deref(g.Owner.ID) == string(codexB) || strings.Contains(g.Owner.Name, "codex-server")) {
				t.Errorf("local Profile A machine_processes leaked Profile B owner: %+v", g.Owner)
			}
		}
		localOracle := testworld.Request(appA, protocol.MachineProcessesMessage{
			Cmd:       protocol.CmdMachineProcesses,
			RequestID: protocol.Ptr("local-codex-oracle"),
			Host:      "",
			Filter:    protocol.Ptr("codex-server-"),
			Sort:      protocol.MachineProcessSortMemory,
			Limit:     100,
		}, protocol.EventMachineProcessesResult, func(m protocol.MachineProcessesResultMessage) bool {
			return m.RequestID == "local-codex-oracle"
		})
		if !localOracle.Success || localOracle.Processes == nil {
			t.Fatalf("local filtered machine_processes failed: %+v", localOracle)
		}
		for _, g := range localOracle.Processes.Groups {
			if g.Owner != nil && g.Owner.Kind == protocol.MachineProcessOwnerKindTerminal {
				t.Errorf("local Profile A filter leaked adapter terminal owner: %+v", g.Owner)
			}
		}

		var (
			seenMu   sync.Mutex
			seenMsgs []protocol.MachineProcessesMessage
		)
		startedAt := "2026-01-01T00:00:00Z"
		startFarOutpostWith(t, w, nil, bridge.Handlers{
			daemon.BridgeCall: func(_ *bridge.Conn, incoming bridge.NewChannel) {
				go bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
					var header struct {
						Cmd string `json:"cmd"`
					}
					if err := json.Unmarshal(raw, &header); err != nil {
						return nil, err
					}
					if header.Cmd != protocol.CmdMachineProcesses {
						return struct{}{}, nil
					}
					var msg protocol.MachineProcessesMessage
					if err := json.Unmarshal(raw, &msg); err != nil {
						return nil, err
					}
					seenMu.Lock()
					seenMsgs = append(seenMsgs, msg)
					seenMu.Unlock()
					return protocol.MachineProcesses{
						CpuWindowMs: 500,
						Total:       10,
						Groups: []protocol.MachineProcessGroup{
							{
								Owner:  &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindSession, ID: protocol.Ptr(string(sessB)), Name: "SecretSideLabel"},
								Count:  1,
								Memory: 4000,
								Processes: []protocol.MachineProcess{
									{Pid: 2001, StartedAt: startedAt, Name: "sleep", Command: "sleep 88881", User: "u", Memory: protocol.Ptr(4000), CpuCores: protocol.Ptr(0.1)},
								},
							},
							{
								Owner:  &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindTerminal, ID: protocol.Ptr("codex-server-foreign"), Name: "ForeignAdapterTitle"},
								Count:  1,
								Memory: 3500,
								Processes: []protocol.MachineProcess{
									{Pid: 2007, StartedAt: startedAt, Name: "codex", Command: "codex app-server", User: "u", Memory: protocol.Ptr(3500), CpuCores: protocol.Ptr(0.1)},
								},
							},
							{
								Owner:  &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindSession, ID: protocol.Ptr("sess-ghost"), Name: "GhostSessionLabel"},
								Count:  1,
								Memory: 3000,
								Processes: []protocol.MachineProcess{
									{Pid: 2002, StartedAt: startedAt, Name: "sleep", Command: "sleep 88882", User: "u", Memory: protocol.Ptr(3000), CpuCores: protocol.Ptr(0.1)},
								},
							},
							{
								Owner:  &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindTerminal, Name: "EmptyIDTerminalTitle"},
								Count:  1,
								Memory: 2500,
								Processes: []protocol.MachineProcess{
									{Pid: 2008, StartedAt: startedAt, Name: "sh", Command: "sh -c empty", User: "u", Memory: protocol.Ptr(2500), CpuCores: protocol.Ptr(0.1)},
								},
							},
							{
								Owner:  &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindSession, Name: "EmptyIDSessionLabel"},
								Count:  1,
								Memory: 2000,
								Processes: []protocol.MachineProcess{
									{Pid: 2003, StartedAt: startedAt, Name: "sleep", Command: "sleep 88883", User: "u", Memory: protocol.Ptr(2000), CpuCores: protocol.Ptr(0.1)},
								},
							},
							{
								Owner:  &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindTerminal, ID: protocol.Ptr("term-orphaned-side"), Name: "OrphanedTerminalTitle"},
								Count:  1,
								Memory: 1750,
								Processes: []protocol.MachineProcess{
									{Pid: 2009, StartedAt: startedAt, Name: "zsh", Command: "zsh orphaned", User: "u", Memory: protocol.Ptr(1750), CpuCores: protocol.Ptr(0.1)},
								},
							},
							{
								Owner:  &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindProgram, ID: protocol.Ptr("mod/prog"), Name: "SecretProgram"},
								Count:  1,
								Memory: 1500,
								Processes: []protocol.MachineProcess{
									{Pid: 2004, StartedAt: startedAt, Name: "worker", Command: "prog-worker", User: "u", Memory: protocol.Ptr(1500), CpuCores: protocol.Ptr(0.1)},
								},
							},
							{
								Owner:  &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindTerminal, ID: protocol.Ptr(string(termA)), Name: "HomeOwnTerminal"},
								Count:  1,
								Memory: 1250,
								Processes: []protocol.MachineProcess{
									{Pid: 2010, StartedAt: startedAt, Name: "sleep", Command: "sleep 88885", User: "u", Memory: protocol.Ptr(1250), CpuCores: protocol.Ptr(0.1)},
								},
							},
							{
								Owner:  &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindSession, ID: protocol.Ptr(string(sessA)), Name: "HomeOwnLabel"},
								Count:  1,
								Memory: 1000,
								Processes: []protocol.MachineProcess{
									{Pid: 2005, StartedAt: startedAt, Name: "sleep", Command: "sleep 88884", User: "u", Memory: protocol.Ptr(1000), CpuCores: protocol.Ptr(0.1)},
								},
							},
							{
								Owner:  &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindAttn, Name: "attn"},
								Count:  1,
								Memory: 500,
								Processes: []protocol.MachineProcess{
									{Pid: 2006, StartedAt: startedAt, Name: "attn", Command: "attn daemon", User: "u", Memory: protocol.Ptr(500), CpuCores: protocol.Ptr(0.1)},
								},
							},
						},
					}, nil
				})
			},
		})

		appA.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		far := testworld.Await(appA, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID

		query := func(reqID, filter string, limit int) protocol.MachineProcessesResultMessage {
			msg := protocol.MachineProcessesMessage{
				Cmd:       protocol.CmdMachineProcesses,
				RequestID: protocol.Ptr(reqID),
				Host:      far,
				Sort:      protocol.MachineProcessSortMemory,
				Limit:     limit,
			}
			if filter != "" {
				msg.Filter = protocol.Ptr(filter)
			}
			return testworld.Request(appA, msg, protocol.EventMachineProcessesResult, func(m protocol.MachineProcessesResultMessage) bool {
				return m.RequestID == reqID
			})
		}

		for _, forbidden := range []string{"SecretSideLabel", "ForeignAdapterTitle", "GhostSessionLabel", "EmptyIDTerminalTitle", "EmptyIDSessionLabel", "OrphanedTerminalTitle", "SecretProgram"} {
			res := query("oracle-"+forbidden, forbidden, 10)
			if !res.Success || res.Processes == nil {
				t.Fatalf("filtered query %q failed: %+v", forbidden, res)
			}
			if res.Processes.Total != 0 || len(res.Processes.Groups) != 0 {
				t.Errorf("filtered query %q leaked foreign owner via filter oracle: %+v", forbidden, res.Processes)
			}
		}

		seenMu.Lock()
		for i, sent := range seenMsgs {
			if sent.Filter != nil {
				t.Errorf("bridge request %d forwarded filter %q to outpost; want stripped", i, *sent.Filter)
			}
			if sent.Limit != math.MaxInt32 {
				t.Errorf("bridge request %d sent limit %d; want %d for home-side post-redaction filtering", i, sent.Limit, math.MaxInt32)
			}
		}
		seenMu.Unlock()

		own := query("own-label", "HomeOwnLabel", 10)
		if !own.Success || own.Processes == nil || own.Processes.Total != 1 || len(own.Processes.Groups) != 1 || own.Processes.Groups[0].Owner == nil || protocol.Deref(own.Processes.Groups[0].Owner.ID) != string(sessA) {
			t.Fatalf("own session label query = %+v; want sessA", own)
		}

		ownTerm := query("own-term", "HomeOwnTerminal", 10)
		if !ownTerm.Success || ownTerm.Processes == nil || ownTerm.Processes.Total != 1 || len(ownTerm.Processes.Groups) != 1 || ownTerm.Processes.Groups[0].Owner == nil || protocol.Deref(ownTerm.Processes.Groups[0].Owner.ID) != string(termA) {
			t.Fatalf("own terminal label query = %+v; want termA", ownTerm)
		}

		byCmd := query("foreign-cmd", "88881", 10)
		if !byCmd.Success || byCmd.Processes == nil || byCmd.Processes.Total != 1 || len(byCmd.Processes.Groups) != 1 {
			t.Fatalf("foreign command query = %+v; want 1 redacted process", byCmd)
		}
		if byCmd.Processes.Groups[0].Owner == nil || byCmd.Processes.Groups[0].Owner.Kind != protocol.MachineProcessOwnerKindAttn || byCmd.Processes.Groups[0].Owner.Name != "attn" {
			t.Errorf("foreign command owner = %+v; want redacted attn owner", byCmd.Processes.Groups[0].Owner)
		}

		cappedAttn := query("attn-limit", "attn", 2)
		if !cappedAttn.Success || cappedAttn.Processes == nil || cappedAttn.Processes.Total != 8 || len(cappedAttn.Processes.Groups) != 1 {
			t.Fatalf("attn limited query = %+v; want total=8 in 1 attn group", cappedAttn)
		}
		if cappedAttn.Processes.Groups[0].Count != 8 || len(cappedAttn.Processes.Groups[0].Processes) != 2 || cappedAttn.Processes.Groups[0].Processes[0].Pid != 2001 || cappedAttn.Processes.Groups[0].Processes[1].Pid != 2007 {
			t.Errorf("attn limited group = %+v; want count=8 and top 2 pids [2001, 2007]", cappedAttn.Processes.Groups[0])
		}

		all := query("unfiltered", "", 100)
		if !all.Success || all.Processes == nil || len(all.Processes.Groups) != 3 {
			t.Fatalf("unfiltered remote query = %+v; want 3 groups (merged attn + own termA + own sessA)", all)
		}
		if all.Processes.Groups[0].Owner == nil || all.Processes.Groups[0].Owner.Kind != protocol.MachineProcessOwnerKindAttn || all.Processes.Groups[0].Count != 8 || len(all.Processes.Groups[0].Processes) != 8 {
			t.Errorf("merged attn group = %+v; want single attn group with 8 processes", all.Processes.Groups[0])
		}
		if all.Processes.Groups[1].Owner == nil || protocol.Deref(all.Processes.Groups[1].Owner.ID) != string(termA) {
			t.Errorf("second group = %+v; want own termA", all.Processes.Groups[1])
		}
		if all.Processes.Groups[2].Owner == nil || protocol.Deref(all.Processes.Groups[2].Owner.ID) != string(sessA) {
			t.Errorf("third group = %+v; want own sessA", all.Processes.Groups[2])
		}
	})
}

func TestARequestAboutAnotherProfilesVentOrUsageIsRefusedInItsOwnResult(t *testing.T) {
	w := newWorld(t)
	homeApp := w.App()
	home := homeApp.SelectedProfile()
	setSetting(t, homeApp, "analytics.enabled", "true")
	vent := recordInjectedVent(t, w, "attn seed tend refused a seed held by a session that ended.")
	side := w.TrustedApp(string(createProfile(homeApp, "Side").ID))

	refused := func(what string, success bool, reason *string) {
		t.Helper()
		if success || protocol.Deref(reason) == "" {
			t.Errorf("%s from another profile answered success %v, error %q; want it refused", what, success, protocol.Deref(reason))
		}
	}
	sent := setVentSend(side, vent.ID, true)
	refused("sending a vent", sent.Success, sent.Error)
	filed := setVentKind(side, vent.ID, protocol.VentKindTools)
	refused("filing a vent", filed.Success, filed.Error)
	dismissed := testworld.Request(side, protocol.SetVentDismissedMessage{Cmd: protocol.CmdSetVentDismissed, RequestID: "dismiss", VentID: vent.ID, Dismissed: true},
		protocol.EventSetVentDismissedResult, func(r protocol.SetVentDismissedResultMessage) bool { return r.RequestID == "dismiss" })
	refused("dismissing a vent", dismissed.Success, dismissed.Error)
	planted := testworld.Request(side, protocol.PlantVentSeedMessage{Cmd: protocol.CmdPlantVentSeed, RequestID: "plant", VentID: vent.ID},
		protocol.EventPlantVentSeedResult, func(r protocol.PlantVentSeedResultMessage) bool { return r.RequestID == "plant" })
	refused("planting a vent", planted.Success, planted.Error)
	unplanted := testworld.Request(side, protocol.UnplantVentSeedMessage{Cmd: protocol.CmdUnplantVentSeed, RequestID: "unplant", VentID: vent.ID},
		protocol.EventUnplantVentSeedResult, func(r protocol.UnplantVentSeedResultMessage) bool { return r.RequestID == "unplant" })
	refused("unplanting a vent", unplanted.Success, unplanted.Error)
	usage := testworld.Request(side, protocol.GetCommandUsageMessage{Cmd: protocol.CmdGetCommandUsage, RequestID: "usage", ProfileID: protocol.ProfileID(home)},
		protocol.EventGetCommandUsageResult, func(r protocol.GetCommandUsageResultMessage) bool { return r.RequestID == "usage" })
	refused("reading command usage", usage.Success, usage.Error)
	counted := testworld.Request(side, protocol.RecordCommandUsageMessage{Cmd: protocol.CmdRecordCommandUsage, RequestID: "count", CommandID: "a.b", ProfileID: protocol.ProfileID(home)},
		protocol.EventRecordCommandUsageResult, func(r protocol.RecordCommandUsageResultMessage) bool { return r.RequestID == "count" })
	refused("counting a command", counted.Success, counted.Error)
	costs := testworld.Request(side, protocol.ModelCostsMessage{Cmd: protocol.CmdModelCosts, RequestID: protocol.Ptr("costs"), Days: 7, ProfileID: protocol.Ptr(protocol.ProfileRef(home))},
		protocol.EventModelCostsResult, func(r protocol.WebSocketEvent) bool { return protocol.Deref(r.RequestID) == "costs" })
	refused("reading model costs", protocol.Deref(costs.Success), costs.Error)
}
