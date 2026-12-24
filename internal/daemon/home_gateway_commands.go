package daemon

import (
	"encoding/json"
	"errors"
	"fmt"
	"reflect"

	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

type homeGatewayCommand func(d *Daemon, conn *homeGatewayConn, cmd string, frame []byte) error

type homeGatewayAddress struct {
	RequestID  string `json:"request_id"`
	TerminalID string `json:"terminal_id"`
	AskID      string `json:"ask_id"`
	SeedID     string `json:"seed_id"`
	SessionID  string `json:"session_id"`
	CrewMember string `json:"crew_member"`
	ArtifactID string `json:"artifact_id"`
	Courier    string `json:"courier"`
}

var homeGatewayCommands = map[string]homeGatewayCommand{
	"approval_rules":       homeGatewayServes((*Daemon).homeGatewayApprovalRules, chatResultUnread),
	"approval_rule_revoke": homeGatewayServes((*Daemon).homeGatewayApprovalRuleRevoke, chatResultUnread),
	"artifact_close":       homeGatewayServes((*Daemon).homeGatewayArtifactClose, nil),
	"artifact_comment":     homeGatewayServes((*Daemon).homeGatewayArtifactComment, artifactCommentUnread),
	"artifact_get":         homeGatewayServes((*Daemon).homeGatewayArtifactGet, artifactGetUnread),
	"artifact_open":        homeGatewayServes((*Daemon).homeGatewayArtifactOpen, nil),
	"ask_answer":           homeGatewayServes((*Daemon).homeGatewayAnswerAsk, askAnswerUnread),
	"ask_command_open":     homeGatewayServes((*Daemon).homeGatewayAskCommandOpenLater, askCommandOpenUnread),
	"ask_dismiss":          homeGatewayServes((*Daemon).homeGatewayDismissAsk, askDismissUnread),
	"ask_image":            homeGatewayServes((*Daemon).homeGatewayAskImage, askImageUnread),
	"ask_seed_mentions":    homeGatewayServes((*Daemon).homeGatewayAskSeedMentions, askSeedMentionsUnread),
	"card_unwatch":         homeGatewayServes((*Daemon).homeGatewayCardUnwatch, nil),
	"card_watch":           homeGatewayServes((*Daemon).homeGatewayCardWatch, nil),
	"chat_approve":         homeGatewayServes((*Daemon).homeGatewayChatApproveLater, chatApproveUnread),
	"chat_continue":        homeGatewayServes((*Daemon).homeGatewayChatContinue, chatResultUnread),
	"chat_draft_save":      homeGatewayServes((*Daemon).homeGatewayChatDraftSave, chatDraftSaveUnread),
	"chat_picture":         homeGatewayServes((*Daemon).homeGatewayChatPictureLater, chatPictureUnread),
	"chat_rows":            homeGatewayServes((*Daemon).homeGatewayChatRows, chatRowsUnread),
	"chat_stop":            homeGatewayServes((*Daemon).homeGatewayChatStop, chatResultUnread),
	"chat_watch":           homeGatewayServes((*Daemon).homeGatewayChatWatch, chatWatchUnread),
	"courier_ack":          homeGatewayServes((*Daemon).homeGatewayCourierAck, nil),
	"courier_close":        homeGatewayServes((*Daemon).homeGatewayCourierClose, nil),
	"crew_start":           homeGatewayServes((*Daemon).homeGatewayCrewStartLater, crewStartUnread),
	"file_chunk":           homeGatewayServes((*Daemon).homeGatewayFileChunkLater, fileUnread),
	"file_close":           homeGatewayServes((*Daemon).homeGatewayFileClose, nil),
	"file_open":            homeGatewayServes((*Daemon).homeGatewayFileOpenLater, fileUnread),
	"module_run":           homeGatewayServes((*Daemon).homeGatewayModuleRunLater, moduleResultUnread),
	"module_write":         homeGatewayServes((*Daemon).homeGatewayModuleWrite, moduleResultUnread),
	"seed_block_toggle":    homeGatewayServes((*Daemon).homeGatewaySeedBlockToggle, seedResultUnread),
	"seed_body_get":        homeGatewayServes((*Daemon).homeGatewaySeedBodyGet, seedGetUnread),
	"seed_get":             homeGatewayServes((*Daemon).homeGatewaySeedGet, seedGetUnread),
	"seed_lookup":          homeGatewayServes((*Daemon).homeGatewaySeedLookup, seedLookupUnread),
	"seed_note":            homeGatewayServes((*Daemon).homeGatewaySeedNote, seedResultUnread),
	"seed_move":            homeGatewayServes((*Daemon).homeGatewaySeedMove, seedResultUnread),
	"seed_wait_end":        homeGatewayServes((*Daemon).homeGatewaySeedWaitEnd, seedResultUnread),
	"sessions_closed":      homeGatewayServes((*Daemon).homeGatewaySessionsClosed, sessionsClosedUnread),
	"submit_prompt":        homeGatewayServes((*Daemon).homeGatewaySubmitPromptLater, submitPromptUnread),
	"surface_action":       homeGatewayServes((*Daemon).homeGatewaySurfaceActionLater, surfaceActionUnread),
	"surface_close":        homeGatewayServes((*Daemon).homeGatewaySurfaceClose, nil),
	"surface_open":         homeGatewayServes((*Daemon).homeGatewaySurfaceOpen, nil),
	"terminal_attach":      homeGatewayServes((*Daemon).homeGatewayTerminalAttach, terminalCommandUnread),
	"terminal_credit":      homeGatewayServes((*Daemon).homeGatewayTerminalCredit, terminalCommandUnread),
	"terminal_detach":      homeGatewayServes((*Daemon).homeGatewayTerminalDetach, terminalCommandUnread),
	"terminal_input":       homeGatewayServes((*Daemon).homeGatewayTerminalInput, terminalCommandUnread),
	"terminal_resize":      homeGatewayServes((*Daemon).homeGatewayTerminalResize, terminalCommandUnread),
	"terminal_focus":       homeGatewayServes((*Daemon).homeGatewayTerminalFocus, terminalCommandUnread),
	"pairing_revoke":       homeGatewayServes((*Daemon).homeGatewayRevokePairing, pairingRevokeUnread),
	"push_bell_set":        homeGatewayServes((*Daemon).homeGatewayPushBellSet, pushBellSetUnread),
	"push_bell_clear":      homeGatewayServes((*Daemon).homeGatewayPushBellClear, pushBellClearUnread),
	"push_prefs_set":       homeGatewayServes((*Daemon).homeGatewayPushPrefsSet, pushPrefsSetUnread),
}

func homeGatewayServes[T any](run func(*Daemon, *homeGatewayConn, T) error, unread func(homeGatewayAddress, string) any) homeGatewayCommand {
	return func(d *Daemon, conn *homeGatewayConn, cmd string, frame []byte) error {
		var command T
		if err := json.Unmarshal(frame, &command); err != nil {
			d.logf("Home Gateway: phone %s sent %s, which does not decode: %v", conn.phone.PhoneID, frame, err)
			if unread == nil {
				return nil
			}
			var to homeGatewayAddress
			_ = json.Unmarshal(frame, &to)
			return homeGatewaySend(conn, unread(to, homeGatewayUnreadReason(cmd, err)))
		}
		return run(d, conn, command)
	}
}

func homeGatewayUnreadReason(cmd string, err error) string {
	var mistyped *json.UnmarshalTypeError
	if errors.As(err, &mistyped) && mistyped.Field != "" {
		return fmt.Sprintf("this home could not read %s: %s is a JSON %s where this home reads a JSON %s", cmd, mistyped.Field, mistyped.Value, jsonKind(mistyped.Type))
	}
	return fmt.Sprintf("this home could not read %s: %v", cmd, err)
}

func jsonKind(t reflect.Type) string {
	switch t.Kind() {
	case reflect.String:
		return "string"
	case reflect.Bool:
		return "bool"
	case reflect.Slice, reflect.Array:
		return "array"
	case reflect.Map, reflect.Struct:
		return "object"
	default:
		return "number"
	}
}

func askAnswerUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayAskAnswerResult{Event: "ask_answer_result", RequestID: to.RequestID, AskID: to.AskID, Error: &why}
}

func askDismissUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayAskDismissResult{Event: "ask_dismiss_result", RequestID: to.RequestID, AskID: to.AskID, Error: &why}
}

func askImageUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayAskImageError{Event: "ask_image_error", RequestID: to.RequestID, Message: why}
}

func chatPictureUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayChatPictureError{Event: "chat_picture_error", RequestID: to.RequestID, Message: why}
}

func chatDraftSaveUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayChatDraftSaveResult{Event: "chat_draft_save_result", RequestID: to.RequestID, Error: &why}
}

func askSeedMentionsUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayAskSeedMentionsResult{Event: "ask_seed_mentions_result", RequestID: to.RequestID, Mentions: []homegateway.HomeGatewaySeedMention{}, Error: &why}
}

func chatApproveUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayChatApproveResult{Event: "chat_approve_result", RequestID: to.RequestID, Error: &why}
}

func crewStartUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayCrewStartResult{Event: "crew_start_result", RequestID: to.RequestID, CrewMember: to.CrewMember, Error: &why}
}

func seedGetUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewaySeedError{Event: "seed_error", RequestID: to.RequestID, Message: why}
}

func seedLookupUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewaySeedLookupResult{Event: "seed_lookup_result", RequestID: to.RequestID, Seeds: []homegateway.HomeGatewaySeed{}, Error: &why}
}

func sessionsClosedUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewaySessionsClosedResult{Event: "sessions_closed_result", RequestID: to.RequestID, Closed: []string{}, Error: &why}
}

func seedResultUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewaySeedResult{Event: "seed_result", RequestID: to.RequestID, SeedID: to.SeedID, Error: &why}
}

func submitPromptUnread(to homeGatewayAddress, why string) any {
	return homegateway.SubmitResult{Event: "submit_result", RequestID: to.RequestID, Message: &why}
}

func terminalCommandUnread(to homeGatewayAddress, why string) any {
	return homegateway.TerminalError{Event: "terminal_error", TerminalID: to.TerminalID, Message: why}
}

func pairingRevokeUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayPairingRevokeResult{Event: "pairing_revoke_result", RequestID: to.RequestID, Error: &why}
}

func pushBellSetUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayPushBellSetResult{Event: "push_bell_set_result", RequestID: to.RequestID, SessionID: to.SessionID, Error: &why}
}

func pushBellClearUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayPushBellClearResult{Event: "push_bell_clear_result", RequestID: to.RequestID, SessionID: to.SessionID, Error: &why}
}

func pushPrefsSetUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayPushPrefsSetResult{Event: "push_prefs_set_result", RequestID: to.RequestID, Error: &why}
}

func (d *Daemon) homeGatewayCrewStartLater(conn *homeGatewayConn, command homegateway.HomeGatewayCrewStart) error {
	d.life.Go("homeGatewayCrewStart", func() { d.homeGatewayCrewStart(conn, command) })
	return nil
}

func (d *Daemon) homeGatewayChatApproveLater(conn *homeGatewayConn, command homegateway.HomeGatewayChatApprove) error {
	d.life.Go("homeGatewayChatApprove", func() {
		result := homegateway.HomeGatewayChatApproveResult{Event: "chat_approve_result", RequestID: command.RequestID}
		if err := d.homeGatewayChatApprove(conn, command); err != nil {
			result.Error = protocol.Ptr(err.Error())
		}
		_ = homeGatewaySend(conn, result)
	})
	return nil
}

func (d *Daemon) homeGatewayChatApprove(conn *homeGatewayConn, command homegateway.HomeGatewayChatApprove) error {
	sessionID := protocol.SessionID(command.SessionID)
	if session := d.profileStore(conn.phone.ProfileID).GetSession(sessionID); session == nil {
		return fmt.Errorf("session %s is not a session of this pairing's profile", sessionID)
	}
	msg := protocol.ChatApproveMessage{Cmd: protocol.CmdChatApprove, RequestID: command.RequestID, SessionID: sessionID, Call: command.Call, Choice: protocol.ChatApprovalChoice(command.Choice), Patterns: command.Patterns, Words: command.Words}
	_, err := d.answerChatCall(d.life.Context(), msg)
	return err
}

func (d *Daemon) homeGatewaySubmitPromptLater(conn *homeGatewayConn, message homegateway.SubmitPrompt) error {
	d.life.Go("homeGatewaySubmitPrompt", func() { d.homeGatewaySubmitPrompt(conn, message) })
	return nil
}

func (d *Daemon) homeGatewayTerminalAttach(conn *homeGatewayConn, message homegateway.TerminalAttach) error {
	d.homeGatewayAttach(conn, message)
	return nil
}

func (d *Daemon) homeGatewayTerminalCredit(conn *homeGatewayConn, message homegateway.TerminalCredit) error {
	if terminal := conn.terminal(protocol.TerminalID(message.TerminalID)); terminal != nil {
		d.homeGatewayGrant(terminal, message.Bytes)
	}
	return nil
}

func (d *Daemon) homeGatewayTerminalDetach(conn *homeGatewayConn, message homegateway.TerminalDetach) error {
	d.homeGatewayDetach(conn, protocol.TerminalID(message.TerminalID))
	return nil
}

func (d *Daemon) homeGatewayTerminalInput(conn *homeGatewayConn, message homegateway.TerminalInput) error {
	if d.homeGatewayAttached(conn, message.TerminalID) {
		d.homeGatewayInput(conn, protocol.TerminalID(message.TerminalID), message.Data)
	}
	return nil
}

func (d *Daemon) homeGatewayTerminalResize(conn *homeGatewayConn, message homegateway.TerminalResize) error {
	if d.homeGatewayAttached(conn, message.TerminalID) {
		d.homeGatewayRequestSize(conn, protocol.TerminalID(message.TerminalID), message.Cols, message.Rows)
	}
	return nil
}

func (d *Daemon) homeGatewayTerminalFocus(conn *homeGatewayConn, message homegateway.TerminalFocus) error {
	if d.homeGatewayAttached(conn, message.TerminalID) {
		d.claimPtySize(conn, protocol.TerminalID(message.TerminalID))
		d.noteTerminalFocus(protocol.TerminalID(message.TerminalID))
	}
	return nil
}

func (d *Daemon) homeGatewayRevokePairing(conn *homeGatewayConn, command homegateway.HomeGatewayPairingRevoke) error {
	phone := cloudlink.Phone{ID: conn.phone.PhoneID, ProfileID: conn.phone.ProfileID}
	result := homegateway.HomeGatewayPairingRevokeResult{Event: "pairing_revoke_result", RequestID: command.RequestID}
	if err := d.removePhonePairing(phone); err != nil {
		result.Error = protocol.Ptr(err.Error())
		return homeGatewaySend(conn, result)
	}
	sent := homeGatewaySend(conn, result)
	d.phonePairingRemoved(phone)
	return errors.Join(fmt.Errorf("phone %s revoked its pairing with profile %s", phone.ID, phone.ProfileID), sent)
}

func homeGatewayBellDeviceID(phoneID string, scope homegateway.HomeGatewayPushBellScope) (string, error) {
	switch scope {
	case homegateway.HomeGatewayPushBellScopePhone:
		return phoneID, nil
	case homegateway.HomeGatewayPushBellScopeSession:
		return "", nil
	default:
		return "", fmt.Errorf("invalid push bell scope %q", scope)
	}
}

func (d *Daemon) homeGatewayPushBellSet(conn *homeGatewayConn, command homegateway.HomeGatewayPushBellSet) error {
	result := homegateway.HomeGatewayPushBellSetResult{Event: "push_bell_set_result", RequestID: command.RequestID, SessionID: command.SessionID}
	deviceID, err := homeGatewayBellDeviceID(conn.phone.PhoneID, command.Scope)
	if err == nil {
		err = d.setSessionPushBell(conn.phone.ProfileID, deviceID, protocol.SessionID(command.SessionID), string(command.Level), command.Until)
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return homeGatewaySend(conn, result)
}

func (d *Daemon) homeGatewayPushBellClear(conn *homeGatewayConn, command homegateway.HomeGatewayPushBellClear) error {
	result := homegateway.HomeGatewayPushBellClearResult{Event: "push_bell_clear_result", RequestID: command.RequestID, SessionID: command.SessionID}
	deviceID, err := homeGatewayBellDeviceID(conn.phone.PhoneID, command.Scope)
	if err == nil {
		_, err = d.clearSessionPushBell(conn.phone.ProfileID, deviceID, protocol.SessionID(command.SessionID))
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return homeGatewaySend(conn, result)
}

func (d *Daemon) homeGatewayPushPrefsSet(conn *homeGatewayConn, command homegateway.HomeGatewayPushPrefsSet) error {
	result := homegateway.HomeGatewayPushPrefsSetResult{Event: "push_prefs_set_result", RequestID: command.RequestID}
	var level *string
	if command.DefaultLevel != nil {
		s := string(*command.DefaultLevel)
		level = &s
	}
	if command.Rules != nil {
		if _, err := parseHomeGatewayPushRules(*command.Rules); err != nil {
			result.Error = protocol.Ptr(err.Error())
			return homeGatewaySend(conn, result)
		}
	}
	var err error
	if level != nil || command.Paused != nil || command.PausedUntil != nil {
		err = d.setPhonePairingPushPrefs(conn.phone.PhoneID, conn.phone.ProfileID, level, command.Paused, command.PausedUntil)
	}
	if err == nil && command.Rules != nil {
		err = d.setPhonePushRules(conn.phone.ProfileID, *command.Rules)
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return homeGatewaySend(conn, result)
}
