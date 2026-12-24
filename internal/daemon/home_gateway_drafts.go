package daemon

import (
	"errors"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/store"
)

func (g *homeGatewayConns) draftChanged(profileID, sessionID string) {
	g.mu.Lock()
	defer g.mu.Unlock()
	for conn := range g.conns {
		if conn.phone.ProfileID != profileID {
			continue
		}
		conn.changedDraftsMu.Lock()
		conn.changedDrafts[sessionID] = struct{}{}
		conn.changedDraftsMu.Unlock()
		select {
		case conn.draftChanges <- struct{}{}:
		default:
		}
	}
}

func (d *Daemon) homeGatewaySendDrafts(conn *homeGatewayConn) error {
	if conn.api < homeGatewayChatDraftsAPI {
		return nil
	}
	stored, err := d.profileStore(conn.phone.ProfileID).Drafts()
	if err != nil {
		return err
	}
	drafts := []homegateway.HomeGatewayChatDraft{}
	for _, draft := range stored {
		if draft.Owner.Kind == protocol.DraftKindChat {
			drafts = append(drafts, homeGatewayChatDraft(draft))
		}
	}
	return homeGatewaySend(conn, homegateway.HomeGatewayChatDrafts{Event: "chat_drafts", Drafts: drafts})
}

func (d *Daemon) homeGatewaySendDraftChanges(conn *homeGatewayConn) error {
	conn.changedDraftsMu.Lock()
	changed := conn.changedDrafts
	conn.changedDrafts = map[string]struct{}{}
	conn.changedDraftsMu.Unlock()
	if conn.api < homeGatewayChatDraftsAPI {
		return nil
	}
	for sessionID := range changed {
		draft, err := d.profileStore(conn.phone.ProfileID).Draft(protocol.DraftOwner{Kind: protocol.DraftKindChat, ID: sessionID})
		if err != nil {
			return err
		}
		if draft == nil {
			continue
		}
		if err := homeGatewaySend(conn, homegateway.HomeGatewayChatDraftChanged{Event: "chat_draft", Draft: homeGatewayChatDraft(*draft)}); err != nil {
			return err
		}
	}
	return nil
}

func homeGatewayChatDraft(draft protocol.Draft) homegateway.HomeGatewayChatDraft {
	out := homegateway.HomeGatewayChatDraft{SessionID: draft.Owner.ID, Generation: draft.Generation, Pictures: []homegateway.HomeGatewayChatDraftPicture{}}
	if draft.Chat == nil {
		return out
	}
	out.Text = draft.Chat.Text
	if draft.Chat.Markdown != nil {
		out.Text = *draft.Chat.Markdown
	}
	for _, at := range draft.Chat.Pictures {
		out.Pictures = append(out.Pictures, homegateway.HomeGatewayChatDraftPicture{ID: at.Picture.ID, Width: at.Picture.Width, Height: at.Picture.Height})
	}
	return out
}

func (d *Daemon) homeGatewayChatDraftSave(conn *homeGatewayConn, command homegateway.HomeGatewayChatDraftSave) error {
	profileID, sessionID := conn.phone.ProfileID, protocol.SessionID(command.SessionID)
	owner := protocol.DraftOwner{Kind: protocol.DraftKindChat, ID: command.SessionID}
	result := homegateway.HomeGatewayChatDraftSaveResult{Event: "chat_draft_save_result", RequestID: command.RequestID, Generation: command.Generation}
	written, err := d.chatDraftFromPhone(profileID, sessionID, command)
	if err == nil {
		err = d.saveDraft(profileID, protocol.Draft{Owner: owner, Generation: command.Generation, Chat: written})
	}
	var stale *store.StaleDraftError
	switch {
	case errors.As(err, &stale):
		result.Stale, result.Generation = protocol.Ptr(true), stale.Generation
	case err != nil && (errors.Is(err, store.ErrDraftOwnerGone) || !d.chat(d.profileStore(profileID).GetSession(sessionID))):
		result.Closed = protocol.Ptr(true)
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	if sent := homeGatewaySend(conn, result); sent != nil {
		return sent
	}
	if err == nil {
		d.projectDraft(profileID, owner)
	}
	return nil
}

func (d *Daemon) chatDraftFromPhone(profileID string, sessionID protocol.SessionID, command homegateway.HomeGatewayChatDraftSave) (*protocol.ChatDraft, error) {
	if command.Text == "" && len(command.Pictures) == 0 {
		return nil, nil
	}
	written := &protocol.ChatDraft{Markdown: &command.Text}
	for i, id := range command.Pictures {
		picture, err := d.chatPicture(profileID, sessionID, id)
		if err != nil {
			return nil, err
		}
		written.Pictures = append(written.Pictures, protocol.ChatDraftPicture{Number: i + 1, Picture: picture})
	}
	return written, nil
}
