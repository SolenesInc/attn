package daemon

import (
	"errors"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) authorizeWSProfile(client *wsClient, cmd string, msg any) error {
	selected := client.selectedProfile()
	if selected == "" {
		return nil
	}
	switch m := msg.(type) {
	case *protocol.DesktopCreateMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.DesktopSetOrderMessage:
		if err := d.requireClientProfile(selected, m.ProfileID); err != nil {
			return err
		}
		for _, id := range m.DesktopIds {
			if err := d.requireDesktopInProfile(selected, id); err != nil {
				return err
			}
		}
	case *protocol.DesktopSetCurrentMessage:
		if err := d.requireClientProfile(selected, m.ProfileID); err != nil {
			return err
		}
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopResetHomeMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.DesktopCloseMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopRenameMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopReorderMessage:
		if err := d.requireDesktopInProfile(selected, m.DesktopID); err != nil {
			return err
		}
		if err := d.requireDesktopInProfile(selected, protocol.Deref(m.PreviousDesktopID)); err != nil {
			return err
		}
		return d.requireDesktopInProfile(selected, protocol.Deref(m.NextDesktopID))
	case *protocol.DesktopSetActivePaneMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopMoveLeafMessage:
		if err := d.requireDesktopInProfile(selected, m.SourceDesktopID); err != nil {
			return err
		}
		return d.requireDesktopInProfile(selected, protocol.Deref(m.TargetDesktopID))
	case *protocol.DesktopRemoveLeafMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopCloseTileMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopSetSplitRatioMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopMoveInStackMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopSetAccordionMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopSetWantedColsMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopSetNarrowestColsMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopPopOutLeafMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopBringBackLeafMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.DesktopDockTileMessage:
		if err := d.requireDesktopInProfile(selected, m.DesktopID); err != nil {
			return err
		}
		return d.requireSessionInProfile(selected, protocol.Deref(m.TileSessionID))
	case *protocol.DesktopUpdateTileMessage:
		if err := d.requireDesktopInProfile(selected, m.DesktopID); err != nil {
			return err
		}
		return d.requireSessionInProfile(selected, protocol.Deref(m.TileSessionID))
	case *protocol.ForkOfferOpenMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.ForkOfferDismissMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.LaunchDesktopGetMessage:
		return d.requireLaunchDesktopInProfile(selected, string(m.Kind), m.ItemID, nil)
	case *protocol.LaunchDesktopSetMessage:
		return d.requireLaunchDesktopInProfile(selected, string(m.Kind), m.ItemID, m.Setting)
	case *protocol.HomePathSetMessage:
		return d.requireHomePathInProfile(selected, m)
	case *protocol.SetSettingMessage:
		return d.requireClientProfile(selected, protocol.Deref(m.ProfileID))
	case *protocol.PhonePairBeginMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.PhonePairCancelMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.PhonePairingRevokeMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.PhonePairingPushPrefsSetMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.SessionPushBellSetMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SessionPushBellClearMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SenderUnpairMessage:
		return d.requireClientProfile(selected, protocol.Deref(m.ProfileID))
	case *protocol.SessionShowMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SessionReopenMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SpawnSessionMessage:
		if err := d.requireClientProfile(selected, m.ProfileID); err != nil {
			return err
		}
		if m.Placement != nil {
			if err := d.requireDesktopInProfile(selected, protocol.Deref(m.Placement.DesktopID)); err != nil {
				return err
			}
			if err := d.requireAskInProfile(selected, protocol.Deref(m.Placement.AskID)); err != nil {
				return err
			}
		}
	case *protocol.RetryLaunchMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.UnregisterMessage:
		return d.requireSessionInProfile(selected, m.ID)
	case *protocol.KillSessionMessage:
		return d.requireSessionInProfile(selected, m.ID)
	case *protocol.ReloadSessionMessage:
		return d.requireSessionInProfile(selected, m.ID)
	case *protocol.RenameSessionMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SetSessionPriorityMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SetSessionContextWindowCapMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SettleTurnMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SnoozeTurnMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.WakeTurnMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.WaitSessionMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.CancelCountdownMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.AttachSessionMessage:
		return d.requireTerminalInProfile(selected, m.ID)
	case *protocol.DetachSessionMessage:
		return d.requireTerminalInProfile(selected, m.ID)
	case *protocol.GetScreenSnapshotMessage:
		return d.requireTerminalInProfile(selected, m.ID)
	case *protocol.GetKittyImageMessage:
		return d.requireTerminalInProfile(selected, m.ID)
	case *protocol.PtyInputMessage:
		return d.requireTerminalInProfile(selected, m.ID)
	case *protocol.PtyResizeMessage:
		return d.requireTerminalInProfile(selected, m.ID)
	case *protocol.TerminalPointerActivityMessage:
		return d.requireTerminalInProfile(selected, m.ID)
	case *protocol.TerminalFocusMessage:
		return d.requireTerminalInProfile(selected, m.ID)
	case *protocol.TerminalReadTextMessage:
		return d.requireTerminalInProfile(selected, m.TerminalID)
	case *protocol.SessionMessagesGetMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SessionAnnotationsGetMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SessionAnnotationsSaveMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SessionAnnotationsClearMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.SessionAnnotationsSubmitMessage:
		return d.requireSessionInProfile(selected, m.SessionID)
	case *protocol.MarkdownAnnotationsSubmitMessage:
		if target := protocol.SessionID(strings.TrimSpace(protocol.Deref(m.TargetSessionID))); target != "" {
			return d.requireSessionInProfile(selected, target)
		}
	case *protocol.ChatWatchMessage:
		return d.requireChatInProfile(selected, m.SessionID)
	case *protocol.ChatRowsMessage:
		return d.requireChatInProfile(selected, m.SessionID)
	case *protocol.ChatSendMessage:
		return d.requireChatInProfile(selected, m.SessionID)
	case *protocol.ChatStopMessage:
		return d.requireChatInProfile(selected, m.SessionID)
	case *protocol.ChatApproveMessage:
		return d.requireChatInProfile(selected, m.SessionID)
	case *protocol.ChatContinueMessage:
		return d.requireChatInProfile(selected, m.SessionID)
	case *protocol.ChatModelMessage:
		return d.requireChatInProfile(selected, m.SessionID)
	case *protocol.DelegateMessage:
		if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
			return err
		}
		return d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID))
	case *protocol.CrewStartMessage:
		return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
	case *protocol.CrewCharterGetMessage:
		return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
	case *protocol.CrewCharterSetMessage:
		return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
	case *protocol.CrewHandoffsGetMessage:
		return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
	case *protocol.CrewHandoffGetMessage:
		return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
	case *protocol.CrewCloseMessage:
		return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
	case *protocol.CrewApplyMessage:
		return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
	case *protocol.CrewRenameMessage:
		return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
	case *protocol.CrewSetMessage:
		if err := d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member); err != nil {
			return err
		}
		if m.LaunchDesktopSetting != nil {
			return d.requireDesktopInProfile(selected, protocol.Deref(m.LaunchDesktopSetting.DesktopID))
		}
	case *protocol.AutomationApplyMessage:
		if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
			return err
		}
		if m.ExpectedID != nil {
			if err := d.requireAutomationInProfile(selected, *m.ExpectedID); err != nil {
				return err
			}
		}
		if m.LaunchDesktopSetting != nil {
			return d.requireDesktopInProfile(selected, protocol.Deref(m.LaunchDesktopSetting.DesktopID))
		}
	case *protocol.AutomationDefinitionGetMessage:
		return d.requireAutomationInProfile(selected, m.DefinitionID)
	case *protocol.AutomationRunsGetMessage:
		return d.requireAutomationInProfile(selected, m.DefinitionID)
	case *protocol.AutomationSetEnabledMessage:
		return d.requireAutomationInProfile(selected, m.DefinitionID)
	case *protocol.AutomationDeleteMessage:
		return d.requireAutomationInProfile(selected, m.DefinitionID)
	case *protocol.AutomationCleanupMessage:
		return d.requireAutomationInProfile(selected, m.DefinitionID)
	case *protocol.AutomationRunMessage:
		return d.requireAutomationInProfile(selected, m.DefinitionID)
	case *protocol.RunModuleCommandMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.ChangeModuleDataMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.ModulePictureReadMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.SurfaceActionMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.AskAnswerMessage:
		return d.requireAskInProfile(selected, m.AskID)
	case *protocol.AskFollowUpMessage:
		if d.requireAskInProfile(selected, m.AskID) != nil {
			return errAskForgotten
		}
		return nil
	case *protocol.AskDraftSaveMessage:
		return d.requireAskInProfile(selected, m.AskID)
	case *protocol.AskImageMessage:
		return d.requireAskInProfile(selected, m.AskID)
	case *protocol.AskSeedMentionsMessage:
		return d.requireAskInProfile(selected, m.AskID)
	case *protocol.ViewStartMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.ViewRunMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.ViewAnswerMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.ViewSendMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.OpenMarkdownMessage:
		return d.requireSessionInProfile(selected, protocol.Deref(m.SessionID))
	case *protocol.OpenSeedMessage:
		if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
			return err
		}
		return d.requireSessionInProfile(selected, protocol.Deref(m.SessionID))
	case *protocol.WorktreeKeepMessage:
		return d.requireWorktreeAccessInProfile(selected, m.Path)
	case *protocol.KeptConversationKeepMessage:
		return d.requireKeptConversationInProfile(selected, m.SessionID)
	case *protocol.KeptConversationForgetMessage:
		return d.requireKeptConversationInProfile(selected, m.SessionID)
	case *protocol.RestartSharedCodexMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.InstallCodexUpdateMessage:
		return d.requireDesktopInProfile(selected, m.DesktopID)
	case *protocol.GetCommandUsageMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	case *protocol.RecordCommandUsageMessage:
		return d.requireClientProfile(selected, m.ProfileID)
	}
	return nil
}

func (d *Daemon) requireClientProfile(selected, requested string) error {
	requested = strings.TrimSpace(requested)
	if requested == "" || requested == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "request targets profile %q; client belongs to profile %q", requested, selected)
}

func (d *Daemon) sessionProfileOwner(id protocol.SessionID) string {
	id = protocol.TrimID(id)
	if id == "" || d.store == nil {
		return ""
	}
	if session := d.store.Get(id); session != nil {
		return session.ProfileID
	}
	if profileID, err := d.store.SessionProfileID(id); err == nil {
		return profileID
	}
	return ""
}

func (d *Daemon) isMoveCheckSession(id protocol.SessionID) bool {
	id = protocol.TrimID(id)
	return id != "" && d.terminals().hasMoveCheckSession(id)
}

func (d *Daemon) isMoveCheckTerminal(t harness.TerminalID) bool {
	t = protocol.TrimID(t)
	return t != "" && d.terminals().isMoveCheck(t)
}

func (d *Daemon) requireSessionInProfile(selected string, id protocol.SessionID) error {
	id = protocol.TrimID(id)
	if id == "" {
		return nil
	}
	if d.isMoveCheckSession(id) {
		return nil
	}
	owner := d.sessionProfileOwner(id)
	if owner == "" || owner == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "session %s belongs to profile %q, not profile %q", id, owner, selected)
}

func (d *Daemon) requireChatInProfile(selected string, id protocol.SessionID) error {
	if err := d.requireSessionInProfile(selected, id); err != nil {
		return harness.NoChat(id)
	}
	return nil
}

func (d *Daemon) terminalSessionOwner(id protocol.TerminalID) protocol.SessionID {
	id = protocol.TrimID(id)
	if id == "" {
		return ""
	}
	sessionID := d.terminals().owner(harness.TerminalID(id))
	if sessionID == "" {
		sessionID = d.sessionInTerminal(id)
	}
	if sessionID == "" {
		sessionID = protocol.SessionID(id)
	}
	return sessionID
}

func (d *Daemon) requireTerminalInProfile(selected string, id protocol.TerminalID) error {
	id = protocol.TrimID(id)
	if id == "" {
		return nil
	}
	if d.isMoveCheckTerminal(harness.TerminalID(id)) {
		return nil
	}
	return d.requireSessionInProfile(selected, d.terminalSessionOwner(id))
}

func (d *Daemon) requireDesktopInProfile(selected, desktopID string) error {
	desktopID = strings.TrimSpace(desktopID)
	if desktopID == "" || d.store == nil {
		return nil
	}
	desktop, err := d.store.GetDesktop(desktopID)
	if err != nil {
		return nil
	}
	if desktop.ProfileID == "" || desktop.ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "desktop %s belongs to profile %q, not profile %q", desktopID, desktop.ProfileID, selected)
}

func (d *Daemon) requireAskInProfile(selected, askID string) error {
	askID = strings.TrimSpace(askID)
	if askID == "" || d.store == nil {
		return nil
	}
	stored, err := d.store.GetAsk(askID)
	if err != nil {
		return nil
	}
	shown, err := d.readAsk(stored)
	if err != nil {
		return nil
	}
	if askShownIn(selected, shown.profileID) {
		return nil
	}
	return profiles.Errorf(profiles.CodeNotFound, "ask %s not found", askID)
}

func (d *Daemon) requireCrewRequestInProfile(selected string, profileID *string, sourceSessionID *protocol.SessionID, memberRef string) error {
	if err := d.requireClientProfile(selected, protocol.Deref(profileID)); err != nil {
		return err
	}
	if err := d.requireSessionInProfile(selected, protocol.Deref(sourceSessionID)); err != nil {
		return err
	}
	memberRef = strings.TrimSpace(memberRef)
	if memberRef == "" {
		return nil
	}
	if _, found, err := d.crewMemberIn(selected, memberRef); err == nil && found {
		return nil
	}
	if member, found := d.crewMemberKeyed(memberRef); found && member.ProfileID != "" && member.ProfileID != selected {
		profileName := selected
		if profile, err := d.store.GetProfile(selected); err == nil && profile.Name != "" {
			profileName = profile.Name
		}
		return protocol.Refuse(protocol.RefusalNotFound, "no crew member named %q in profile %q; {attn crew list} names the roster", memberRef, profileName)
	}
	return nil
}

func (d *Daemon) requireAutomationInProfile(selected string, definitionID int) error {
	if definitionID == 0 || d.store == nil {
		return nil
	}
	definition, err := d.store.GetAutomationDefinition(definitionID)
	if err != nil || definition == nil {
		return nil
	}
	if definition.ProfileID == "" || definition.ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeNotFound, "automation %d not found", definitionID)
}

func (d *Daemon) requireHomePathInProfile(selected string, msg *protocol.HomePathSetMessage) error {
	switch msg.Record {
	case store.HomeBoundCrew:
		member, _, err := d.crewMember(msg.ID)
		if err != nil {
			return nil
		}
		if member.ProfileID != "" && member.ProfileID != selected {
			return profiles.Errorf(profiles.CodeCrossProfile, "crew member %s belongs to profile %q, not profile %q", msg.ID, member.ProfileID, selected)
		}
	case store.HomeBoundAutomation:
		id, err := strconv.Atoi(msg.ID)
		if err != nil {
			return nil
		}
		return d.requireAutomationInProfile(selected, id)
	}
	return nil
}

func (d *Daemon) requireLaunchDesktopInProfile(selected, kind, itemID string, setting *protocol.LaunchDesktopSetting) error {
	if setting != nil {
		if err := d.requireDesktopInProfile(selected, protocol.Deref(setting.DesktopID)); err != nil {
			return err
		}
	}
	itemID = strings.TrimSpace(itemID)
	if itemID == "" || d.store == nil {
		return nil
	}
	item, err := d.store.LaunchDesktopItem(kind, itemID)
	if err != nil {
		return nil
	}
	if item.ProfileID == "" || item.ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "%s %s belongs to profile %q, not profile %q", kind, itemID, item.ProfileID, selected)
}

func (d *Daemon) requireWorktreeAccessInProfile(selected, path string) error {
	if strings.TrimSpace(path) == "" {
		return nil
	}
	if d.worktreeAccessFor(d.life.Context(), selected).allows("", path) {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "worktree %s belongs to another profile", path)
}

func (d *Daemon) requireKeptConversationInProfile(selected, ref string) error {
	ref = strings.TrimSpace(ref)
	if ref == "" || d.store == nil {
		return nil
	}
	trimmed := ref
	for _, prefix := range []string{"session:", "conversation:"} {
		if after, ok := strings.CutPrefix(trimmed, prefix); ok {
			trimmed = after
			break
		}
	}
	entries, err := d.store.ConversationSessions(trimmed)
	if err != nil || len(entries) == 0 {
		if err := d.requireSessionInProfile(selected, protocol.SessionID(trimmed)); err != nil {
			return err
		}
		if match, err := d.resolveSession(trimmed, ""); err == nil {
			return d.requireSessionInProfile(selected, match.ID())
		}
		return nil
	}
	hasOther := false
	for _, entry := range entries {
		if entry.ProfileID == selected || entry.ProfileID == "" {
			return nil
		}
		hasOther = true
	}
	if hasOther {
		return profiles.Errorf(profiles.CodeCrossProfile, "conversation %s belongs to another profile", ref)
	}
	return nil
}

func (d *Daemon) sendWSProfileRefusal(client *wsClient, cmd string, msg any, err error) {
	reason := err.Error()
	code := protocol.ProfileErrorCodeCrossProfile
	var profileErr *profiles.Error
	if errors.As(err, &profileErr) {
		code = protocol.ProfileErrorCode(profileErr.Code)
	}
	switch m := msg.(type) {
	case *protocol.DesktopCreateMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetOrderMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetCurrentMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopResetHomeMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopCloseMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopRenameMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopReorderMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetActivePaneMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopMoveLeafMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopRemoveLeafMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopCloseTileMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetSplitRatioMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopMoveInStackMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetAccordionMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetWantedColsMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetNarrowestColsMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopPopOutLeafMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopBringBackLeafMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopDockTileMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopUpdateTileMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.ForkOfferOpenMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.LaunchDesktopGetMessage:
		d.sendToClient(client, protocol.LaunchDesktopResultMessage{Event: protocol.EventLaunchDesktopResult, Action: cmd, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.LaunchDesktopSetMessage:
		d.sendToClient(client, protocol.LaunchDesktopResultMessage{Event: protocol.EventLaunchDesktopResult, Action: cmd, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.HomePathSetMessage:
		d.sendToClient(client, protocol.HomePathSetResultMessage{Event: protocol.EventHomePathSetResult, RequestID: m.RequestID, Success: false, Error: protocol.Ptr(reason)})
	case *protocol.SetSettingMessage:
		selected := client.selectedProfile()
		d.sendToClient(client, &protocol.SettingsUpdatedMessage{
			Event:      protocol.EventSettingsUpdated,
			RequestID:  m.RequestID,
			ChangedKey: protocol.Ptr(m.Key),
			Success:    protocol.Ptr(false),
			Error:      protocol.Ptr(reason),
			Settings:   d.settingsSnapshot(selected),
			ProfileID:  protocol.Ptr(selected),
		})
	case *protocol.PhonePairBeginMessage:
		d.sendToClient(client, protocol.PhonePairBeginResultMessage{Event: protocol.EventPhonePairBeginResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.PhonePairCancelMessage:
		d.sendToClient(client, protocol.PhonePairCancelResultMessage{Event: protocol.EventPhonePairCancelResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.PhonePairingRevokeMessage:
		d.sendToClient(client, protocol.PhonePairingRevokeResultMessage{Event: protocol.EventPhonePairingRevokeResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.PhonePairingPushPrefsSetMessage:
		d.sendToClient(client, protocol.PhonePairingPushPrefsSetResultMessage{Event: protocol.EventPhonePairingPushPrefsSetResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.SessionPushBellSetMessage:
		d.sendToClient(client, protocol.SessionPushBellSetResultMessage{Event: protocol.EventSessionPushBellSetResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.SessionPushBellClearMessage:
		d.sendToClient(client, protocol.SessionPushBellClearResultMessage{Event: protocol.EventSessionPushBellClearResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.SenderUnpairMessage:
		d.sendToClient(client, protocol.SenderUnpairResultMessage{Event: protocol.EventSenderUnpairResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.SessionShowMessage:
		d.sendToClient(client, protocol.SessionShowResultMessage{Event: protocol.EventSessionShowResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.SessionReopenMessage:
		d.sendToClient(client, protocol.SessionReopenResultMessage{Event: protocol.EventSessionReopenResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.SpawnSessionMessage:
		d.sendSpawnFailure(client, m.ID, err)
	case *protocol.RetryLaunchMessage:
		d.sendToClient(client, &protocol.RetryLaunchResultMessage{Event: protocol.EventRetryLaunchResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.UnregisterMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
		d.answerSessionClose(client, m.ID, err)
	case *protocol.ReloadSessionMessage:
		d.sendToClient(client, protocol.ReloadSessionResultMessage{Event: protocol.EventReloadSessionResult, ID: m.ID, Error: protocol.Ptr(reason)})
		d.answerCommand(client, m.RequestID, err)
	case *protocol.RenameSessionMessage:
		d.sendRenameResult(client, cmd, protocol.TrimID(m.SessionID), err)
		d.answerCommand(client, m.RequestID, err)
	case *protocol.SetSessionContextWindowCapMessage:
		d.sendToClient(client, protocol.SessionContextWindowCapResultMessage{Event: protocol.EventSessionContextWindowCapResult, SessionID: m.SessionID, Cap: m.Cap, Error: protocol.Ptr(reason)})
	case *protocol.SetSessionPriorityMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.SettleTurnMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.SnoozeTurnMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.WakeTurnMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.WaitSessionMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.CancelCountdownMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.AttachSessionMessage:
		d.sendToClient(client, protocol.AttachResultMessage{Event: protocol.EventAttachResult, ID: m.ID, Error: protocol.Ptr(reason)})
	case *protocol.GetScreenSnapshotMessage:
		d.sendToClient(client, protocol.GetScreenSnapshotResultMessage{Event: protocol.EventGetScreenSnapshotResult, ID: m.ID, Error: protocol.Ptr(reason)})
	case *protocol.GetKittyImageMessage:
		d.sendKittyImageFailure(client, m.ID, m.ImageID, reason)
	case *protocol.TerminalReadTextMessage:
		d.sendToClient(client, protocol.TerminalReadTextResultMessage{Event: protocol.EventTerminalReadTextResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.PtyInputMessage:
		d.sendTerminalRefusal(client, cmd, m.ID, err)
	case *protocol.PtyResizeMessage:
		d.sendTerminalRefusal(client, cmd, m.ID, err)
	case *protocol.SessionMessagesGetMessage:
		d.sendToClient(client, protocol.SessionMessagesGetResultMessage{
			Event: protocol.EventSessionMessagesGetResult, RequestID: m.RequestID, SessionID: protocol.TrimID(m.SessionID),
			Messages: []protocol.SessionMessage{}, Status: protocol.SessionMessageWindowStatusUnavailable, Error: protocol.Ptr(reason),
		})
	case *protocol.SessionAnnotationsGetMessage:
		d.sendToClient(client, protocol.SessionAnnotationsGetResultMessage{
			Event: protocol.EventSessionAnnotationsGetResult, RequestID: m.RequestID, SessionID: m.SessionID,
			Annotations: []protocol.SessionAnnotation{}, Error: protocol.Ptr(reason),
		})
	case *protocol.SessionAnnotationsSaveMessage:
		d.sendToClient(client, protocol.SessionAnnotationsSaveResultMessage{
			Event: protocol.EventSessionAnnotationsSaveResult, RequestID: m.RequestID, SessionID: m.SessionID, Error: protocol.Ptr(reason),
		})
	case *protocol.SessionAnnotationsClearMessage:
		d.sendToClient(client, protocol.SessionAnnotationsClearResultMessage{
			Event: protocol.EventSessionAnnotationsClearResult, RequestID: m.RequestID, SessionID: m.SessionID, Error: protocol.Ptr(reason),
		})
	case *protocol.SessionAnnotationsSubmitMessage:
		d.sendToClient(client, protocol.SessionAnnotationsSubmitResultMessage{
			Event: protocol.EventSessionAnnotationsSubmitResult, RequestID: m.RequestID, SessionID: protocol.TrimID(m.SessionID),
			Status: annotationSubmitStatusError, Error: protocol.Ptr(reason),
		})
	case *protocol.MarkdownAnnotationsSubmitMessage:
		d.sendToClient(client, protocol.MarkdownAnnotationsSubmitResultMessage{
			Event: protocol.EventMarkdownAnnotationsSubmitResult, RequestID: m.RequestID, DocumentUri: m.DocumentUri, SourceKind: m.SourceKind,
			Status: annotationSubmitStatusError, Error: protocol.Ptr(reason),
		})
	case *protocol.ChatWatchMessage:
		d.sendToClient(client, protocol.CourierEndedEvent{Event: protocol.EventCourierEnded, Courier: m.Courier, Reason: reason})
	case *protocol.ChatRowsMessage:
		d.sendToClient(client, &protocol.ChatRowsResultMessage{Event: protocol.EventChatRowsResult, RequestID: m.RequestID, Error: reason})
	case *protocol.ChatSendMessage:
		d.sendToClient(client, protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ChatStopMessage:
		d.sendToClient(client, protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ChatApproveMessage:
		d.sendToClient(client, protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ChatContinueMessage:
		d.sendToClient(client, protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ChatModelMessage:
		d.sendToClient(client, protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.DelegateMessage:
		d.sendToClient(client, protocol.DelegateResultMessage{Event: protocol.EventDelegateResult, RequestID: protocol.Ptr(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewStartMessage:
		d.sendToClient(client, protocol.CrewStartResultMessage{Event: protocol.EventCrewStartResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewCharterGetMessage:
		d.sendToClient(client, protocol.CrewCharterGetResultMessage{Event: protocol.EventCrewCharterGetResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewCharterSetMessage:
		d.sendToClient(client, protocol.CrewCharterSetResultMessage{Event: protocol.EventCrewCharterSetResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewHandoffsGetMessage:
		d.sendToClient(client, protocol.CrewHandoffsGetResultMessage{Event: protocol.EventCrewHandoffsGetResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewHandoffGetMessage:
		d.sendToClient(client, protocol.CrewHandoffGetResultMessage{Event: protocol.EventCrewHandoffGetResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewCloseMessage:
		d.sendToClient(client, protocol.CrewCloseResultMessage{Event: protocol.EventCrewCloseResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewApplyMessage:
		d.sendToClient(client, protocol.CrewApplyResultMessage{Event: protocol.EventCrewApplyResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewRenameMessage:
		d.sendToClient(client, protocol.CrewRenameResultMessage{Event: protocol.EventCrewRenameResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewSetMessage:
		d.sendToClient(client, protocol.CrewSetResultMessage{Event: protocol.EventCrewSetResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.AutomationApplyMessage:
		d.sendToClient(client, protocol.AutomationApplyResultMessage{Event: protocol.EventAutomationApplyResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationDefinitionGetMessage:
		d.sendToClient(client, protocol.AutomationDefinitionResultMessage{Event: protocol.EventAutomationDefinitionResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationRunsGetMessage:
		d.sendToClient(client, protocol.AutomationRunsResultMessage{Event: protocol.EventAutomationRunsResult, RequestID: m.RequestID, DefinitionID: m.DefinitionID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationSetEnabledMessage:
		d.sendToClient(client, protocol.AutomationSetEnabledResultMessage{Event: protocol.EventAutomationSetEnabledResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationDeleteMessage:
		d.sendToClient(client, protocol.AutomationDeleteResultMessage{Event: protocol.EventAutomationDeleteResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationCleanupMessage:
		d.sendToClient(client, protocol.AutomationCleanupResultMessage{Event: protocol.EventAutomationCleanupResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationRunMessage:
		d.sendToClient(client, protocol.AutomationRunResultMessage{Event: protocol.EventAutomationRunResult, RequestID: protocol.Ptr(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.RunModuleCommandMessage:
		d.sendToClient(client, protocol.RunModuleCommandResultEvent{Event: protocol.EventRunModuleCommandResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ChangeModuleDataMessage:
		d.sendToClient(client, protocol.ChangeModuleDataResultEvent{Event: protocol.EventChangeModuleDataResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ModulePictureReadMessage:
		d.sendToClient(client, &protocol.ModulePictureReadResultEvent{Event: protocol.EventModulePictureReadResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.SurfaceActionMessage:
		d.sendToClient(client, protocol.SurfaceActionResultEvent{Event: protocol.EventSurfaceActionResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AskAnswerMessage:
		d.sendToClient(client, protocol.AskAnswerResultMessage{Event: protocol.EventAskAnswerResult, RequestID: m.RequestID, AskID: m.AskID, Error: protocol.Ptr(reason)})
	case *protocol.AskFollowUpMessage:
		d.sendToClient(client, protocol.AskFollowUpResultMessage{Event: protocol.EventAskFollowUpResult, RequestID: m.RequestID, AskID: m.AskID, Error: protocol.Ptr(reason)})
	case *protocol.AskDraftSaveMessage:
		d.sendToClient(client, protocol.AskDraftSaveResultMessage{Event: protocol.EventAskDraftSaveResult, RequestID: m.RequestID, AskID: m.AskID, Error: protocol.Ptr(reason)})
	case *protocol.AskImageMessage:
		d.sendToClient(client, protocol.AskImageResultMessage{Event: protocol.EventAskImageResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AskSeedMentionsMessage:
		d.sendToClient(client, protocol.AskSeedMentionsResultMessage{Event: protocol.EventAskSeedMentionsResult, RequestID: m.RequestID, Mentions: []protocol.AskSeedMention{}, Error: protocol.Ptr(reason)})
	case *protocol.ViewRunMessage:
		d.sendToClient(client, protocol.ViewRunResultMessage{Event: protocol.EventViewRunResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ViewAnswerMessage:
		d.sendToClient(client, protocol.ViewAnswerResultMessage{Event: protocol.EventViewAnswerResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ViewSendMessage:
		d.sendToClient(client, protocol.ViewSendResultMessage{Event: protocol.EventViewSendResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.OpenMarkdownMessage:
		d.sendToClient(client, protocol.OpenMarkdownResultMessage{Event: protocol.EventOpenMarkdownResult, RequestID: m.RequestID, Path: m.Path, Error: protocol.Ptr(reason)})
	case *protocol.OpenSeedMessage:
		d.sendToClient(client, protocol.OpenSeedResultMessage{Event: protocol.EventOpenSeedResult, RequestID: m.RequestID, SeedID: strings.TrimSpace(m.SeedID), Error: protocol.Ptr(reason)})
	case *protocol.WorktreeKeepMessage:
		d.sendToClient(client, &protocol.WebSocketEvent{Event: protocol.EventWorktreeKeepResult, RequestID: m.RequestID, Success: protocol.Ptr(false), Error: protocol.Ptr(reason)})
	case *protocol.KeptConversationKeepMessage:
		d.sendToClient(client, &protocol.WebSocketEvent{Event: protocol.EventKeptConversationKeepResult, RequestID: m.RequestID, Success: protocol.Ptr(false), Error: protocol.Ptr(reason)})
	case *protocol.KeptConversationForgetMessage:
		d.sendToClient(client, &protocol.WebSocketEvent{Event: protocol.EventKeptConversationForgetResult, RequestID: m.RequestID, Success: protocol.Ptr(false), Error: protocol.Ptr(reason)})
	case *protocol.RestartSharedCodexMessage:
		d.sendToClient(client, protocol.RestartSharedCodexResultMessage{Event: protocol.EventRestartSharedCodexResult, RequestID: m.RequestID, ProfileID: m.ProfileID, Error: protocol.Ptr(reason)})
	case *protocol.InstallCodexUpdateMessage:
		d.sendToClient(client, protocol.InstallCodexUpdateResultMessage{Event: protocol.EventInstallCodexUpdateResult, RequestID: m.RequestID, ProfileID: client.selectedProfile(), Error: protocol.Ptr(reason)})
	case *protocol.GetCommandUsageMessage:
		d.sendToClient(client, protocol.GetCommandUsageResultMessage{Event: protocol.EventGetCommandUsageResult, RequestID: m.RequestID, ProfileID: m.ProfileID, Entries: []protocol.CommandUsage{}, Error: protocol.Ptr(reason)})
	case *protocol.RecordCommandUsageMessage:
		d.sendToClient(client, protocol.RecordCommandUsageResultMessage{Event: protocol.EventRecordCommandUsageResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	default:
		d.sendCommandError(client, cmd, reason)
	}
}

func (d *Daemon) sendProfileActionRefusal(client *wsClient, action, requestID string, code protocol.ProfileErrorCode, reason string) {
	d.sendToClient(client, protocol.ProfileActionResultMessage{
		Event:     protocol.EventProfileActionResult,
		RequestID: requestID,
		Action:    action,
		Error:     protocol.Ptr(reason),
		ErrorCode: &code,
	})
}
