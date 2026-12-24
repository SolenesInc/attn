package daemon

import (
	"errors"
	"slices"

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
		d.projectDraft(profileID, msg.Draft.Owner)
	}
}

func (d *Daemon) projectDraft(profileID string, owner protocol.DraftOwner) {
	if owner.Kind == protocol.DraftKindChat {
		d.home.homeGateway.draftChanged(profileID, owner.ID)
	}
	d.projectSnapshot(protocol.EventDraftUpdated+":"+string(owner.Kind)+":"+owner.ID, func() {
		draft, err := d.profileStore(profileID).Draft(owner)
		if err != nil {
			d.logf("drafts: reading the %s draft of %s: %v", owner.Kind, owner.ID, err)
			return
		}
		if draft == nil {
			return
		}
		draft.Files = d.draftFiles(profileID, *draft)
		d.wsHub.PublishToProfile(profileID, &protocol.DraftUpdatedMessage{Event: protocol.EventDraftUpdated, ProfileID: profileID, Draft: *draft})
	})
}

func (d *Daemon) saveDraft(profileID string, draft protocol.Draft) error {
	ps := d.profileStore(profileID)
	if draft.Owner.Kind == protocol.DraftKindChat {
		if session := protocol.SessionID(draft.Owner.ID); !d.chat(ps.GetSession(session)) {
			return harness.NoChat(session)
		}
	}
	return ps.SaveDraft(draft, d.clock.Now())
}

func (d *Daemon) requireDraftOwnerInProfile(selected string, owner protocol.DraftOwner) error {
	switch owner.Kind {
	case protocol.DraftKindChat:
		return d.requireChatInProfile(selected, protocol.SessionID(owner.ID))
	case protocol.DraftKindAsk:
		return d.requireAskInProfile(selected, owner.ID)
	case protocol.DraftKindAnnotations:
		return d.requireSessionInProfile(selected, protocol.SessionID(owner.ID))
	}
	return nil
}

func (d *Daemon) projectDraftWithFile(profileID string, owner protocol.AttachmentOwner) {
	switch owner.Kind {
	case protocol.AttachmentOwnerKindAsk:
		d.projectDraft(profileID, protocol.DraftOwner{Kind: protocol.DraftKindAsk, ID: owner.ID})
	case protocol.AttachmentOwnerKindQuickCapture:
		d.projectDraft(profileID, protocol.DraftOwner{Kind: protocol.DraftKindQuickCapture, ID: profileID})
	}
}

func filesNamedBy(draft protocol.Draft) (protocol.AttachmentOwner, []string) {
	switch {
	case draft.Ask != nil:
		ids := slices.Clone(draft.Ask.Attachments)
		for _, answer := range draft.Ask.Answers {
			ids = append(ids, answer.Attachments...)
		}
		return protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindAsk, ID: draft.Owner.ID}, ids
	case draft.QuickCapture != nil:
		return protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindQuickCapture, ID: draft.QuickCapture.CaptureID}, draft.QuickCapture.Attachments
	}
	return protocol.AttachmentOwner{}, nil
}

func (d *Daemon) draftFiles(profileID string, draft protocol.Draft) []protocol.DraftFile {
	owner, ids := filesNamedBy(draft)
	ps := d.profileStore(profileID)
	var files []protocol.DraftFile
	for _, id := range ids {
		a, err := ps.Attachment(id)
		if err != nil {
			d.logf("drafts: reading file %s of the draft of %s: %v", id, owner.ID, err)
			continue
		}
		if a == nil || !uploadedFor(*a, owner) || (a.State != store.AttachmentStaged && a.State != store.AttachmentReady) {
			continue
		}
		files = append(files, protocol.DraftFile{Attachment: a.Attachment, Ready: a.State == store.AttachmentReady})
	}
	return files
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
	for i := range drafts {
		drafts[i].Files = d.draftFiles(profileID, drafts[i])
	}
	message.Drafts = drafts
	return message
}
