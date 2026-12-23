package daemon

import (
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) registerDraftCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdDraftSave, holdsClient, servedInRecovery, d.handleDraftSave).quiet()
}

func (d *Daemon) handleDraftSave(client *wsClient, msg *protocol.DraftSaveMessage) {
	profileID := client.selectedProfile()
	result := protocol.DraftSaveResultMessage{Event: protocol.EventDraftSaveResult, RequestID: msg.RequestID, Generation: msg.Draft.Generation}
	var stale *store.StaleDraftError
	switch err := d.saveDraft(profileID, msg.Draft); {
	case errors.As(err, &stale):
		result.Stale, result.Generation = protocol.Ptr(true), stale.Generation
	case err != nil:
		result.Error = protocol.Ptr(err.Error())
	default:
		result.Success = true
	}
	d.sendToClient(client, result)
	if result.Success {
		d.projectDraft(profileID, msg.Draft)
	}
}

func (d *Daemon) projectDraft(profileID string, draft protocol.Draft) {
	d.wsHub.PublishToProfile(profileID, &protocol.DraftUpdatedMessage{Event: protocol.EventDraftUpdated, ProfileID: profileID, Draft: draft})
}

func (d *Daemon) saveDraft(profileID string, draft protocol.Draft) error {
	ps := d.profileStore(profileID)
	switch draft.Owner.Kind {
	case protocol.DraftKindChat:
		session := protocol.SessionID(draft.Owner.ID)
		if !d.chat(ps.GetSession(session)) {
			return harness.NoChat(session)
		}
	default:
		return fmt.Errorf("unknown draft kind %q", draft.Owner.Kind)
	}
	return ps.SaveDraft(draft, d.clock.Now())
}

func (d *Daemon) requireDraftOwnerInProfile(selected string, owner protocol.DraftOwner) error {
	if owner.Kind == protocol.DraftKindChat {
		return d.requireChatInProfile(selected, protocol.SessionID(owner.ID))
	}
	return nil
}

func (d *Daemon) draftsSnapshot(profileID string) *protocol.DraftsUpdatedMessage {
	message := &protocol.DraftsUpdatedMessage{Event: protocol.EventDraftsUpdated, ProfileID: profileID, Drafts: []protocol.Draft{}}
	if profileID == "" {
		return message
	}
	drafts, err := d.profileStore(profileID).Drafts()
	if err != nil {
		d.logf("drafts: reading the drafts of profile %s: %v", profileID, err)
		return message
	}
	message.Drafts = drafts
	return message
}
