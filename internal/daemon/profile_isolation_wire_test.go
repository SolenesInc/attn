package daemon_test

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestWSProfileGateBlocksCrossProfileAccess(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	appA := w.TrustedApp()
	homeID := appA.SelectedProfile()
	side := createProfile(appA, "Side")
	appB := w.TrustedApp(side.ID)

	deskB := viewProfile(t, w, side.ID).profile.CurrentDesktopID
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
			Key: "phone_push.roles", Value: "none", ProfileID: protocol.Ptr(side.ID),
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
			if item.ProfileID != homeID {
				t.Errorf("launch_desktop_get leaked item from profile %s: %+v", item.ProfileID, item)
			}
		}
		for _, desktop := range all.Desktops {
			if desktop.ProfileID != homeID {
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
			Cmd: protocol.CmdDesktopCreate, RequestID: "d-create", ProfileID: side.ID,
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

		ann := testworld.Request(appA, protocol.SessionAnnotationsGetMessage{
			Cmd: protocol.CmdSessionAnnotationsGet, RequestID: "ann-b", SessionID: protocol.SessionID(sessB),
		}, protocol.EventSessionAnnotationsGetResult, func(m protocol.SessionAnnotationsGetResultMessage) bool {
			return m.RequestID == "ann-b"
		})
		if ann.Success || protocol.Deref(ann.Error) == "" {
			t.Fatalf("session_annotations_get cross-profile: %+v", ann)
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
			ProfileID: protocol.Ptr(side.ID), Member: "chief",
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
			ProfileID: side.ID, Module: "sessions", Command: "noop",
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
	appB := w.TrustedApp(side.ID)
	sessB := w.Spawn(appB, fakeagent.Claude, w.Path("side-phone-repo"))
	w.Launched(sessB)

	markA := len(appA.Log())
	markB := len(appB.Log())
	begun := beginPhonePairing(appB, side.ID)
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

	if res := beginPhonePairing(appA, side.ID); res.Success || protocol.Deref(res.Error) == "" {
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
	selectProfile(appA, side.ID)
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

func TestProfileSwitchSendsBotsAndHomePathsSnapshots(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	homeID := app.SelectedProfile()
	turnBotsOn(t, app)
	side := createProfile(app, "Side")
	appSide := w.AppOn(side.ID)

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
	selectProfile(app, side.ID)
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
		return m.ProfileID == homeID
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
	appB := w.AppOn(side.ID)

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
		if s.ProfileID != homeID {
			t.Errorf("initial_state for home leaked session %s from profile %s", s.ID, s.ProfileID)
		}
	}
	for _, m := range freshA.Initial.Crew {
		if m.ProfileID != homeID {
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
			if json.Unmarshal(raw, &ev) == nil && ev.Session != nil && ev.Session.ProfileID != homeID {
				t.Errorf("appA received %s for foreign session %s (profile %s)", header.Event, ev.Session.ID, ev.Session.ProfileID)
			}
		case protocol.EventSessionClosed:
			var ev protocol.WebSocketEvent
			if json.Unmarshal(raw, &ev) == nil && ev.SessionLedgerEntry != nil && ev.SessionLedgerEntry.ProfileID != homeID {
				t.Errorf("appA received session_closed for foreign session %s (profile %s)", ev.SessionLedgerEntry.ID, ev.SessionLedgerEntry.ProfileID)
			}
		case protocol.EventSessionsUpdated:
			var ev protocol.WebSocketEvent
			if json.Unmarshal(raw, &ev) == nil {
				for _, s := range ev.Sessions {
					if s.ProfileID != homeID {
						t.Errorf("appA received sessions_updated with foreign session %s (profile %s)", s.ID, s.ProfileID)
					}
				}
			}
		case protocol.EventCrewUpdated:
			var ev protocol.CrewUpdatedMessage
			if json.Unmarshal(raw, &ev) == nil {
				for _, m := range ev.Members {
					if m.ProfileID != homeID {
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
	selectProfile(appA, side.ID)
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

	selectProfile(app, side.ID)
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

	selectProfile(app, side.ID)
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
	appB := w.AppOn(side.ID)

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
