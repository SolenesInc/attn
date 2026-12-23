package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type profileActionOutcome struct {
	profile         *profiles.Profile
	desktops        []profiles.Desktop
	paneID          string
	closedSessionID protocol.SessionID
	moved           []protocol.LeafMoved
	arranges        bool
	publish         func()
	finish          func() (profileActionOutcome, error)
}

func (o profileActionOutcome) withProfile(profile profiles.Profile) profileActionOutcome {
	o.profile = &profile
	return o
}

func (o profileActionOutcome) withPaneID(paneID string) profileActionOutcome {
	o.paneID = paneID
	return o
}

func (d *Daemon) daemonContext() context.Context {
	if d != nil {
		return d.life.Context()
	}
	return context.Background()
}

func (d *Daemon) profileStore(profileID string) store.ProfileStore {
	if d == nil || d.store == nil {
		return store.ProfileStore{}
	}
	return d.store.ForProfile(profileID)
}

func (d *Daemon) clientStore(client *wsClient) store.ProfileStore {
	if client == nil {
		return store.ProfileStore{}
	}
	return d.profileStore(client.selectedProfile())
}

func (d *Daemon) selectProfile(client *wsClient, profileID string) {
	client.identityMu.Lock()
	left := client.selectedProfileID != profileID
	var prevCancel context.CancelFunc
	if left || client.profileCtx == nil {
		prevCancel = client.profileCancel
		client.profileCtx, client.profileCancel = context.WithCancel(d.daemonContext())
	}
	client.selectedProfileID = profileID
	client.identityMu.Unlock()
	if prevCancel != nil {
		prevCancel()
	}
	client.chats.endOutside(profileID)
	if left {
		d.detachProfileSessions(client)
		d.endPhonePairingCodesHeldBy(client)
		d.dropBlockDocsOutside(client, profileID)
		d.dropFsWatchClient(client)
		d.dropLiveDocClient(client)
	}
}

func (c *wsClient) selectedProfile() string {
	c.identityMu.RLock()
	defer c.identityMu.RUnlock()
	return c.selectedProfileID
}

func (c *wsClient) profileContext() (context.Context, string) {
	c.identityMu.RLock()
	defer c.identityMu.RUnlock()
	if c.profileCtx == nil {
		return context.Background(), c.selectedProfileID
	}
	return c.profileCtx, c.selectedProfileID
}

func (c *wsClient) cancelProfileContext() {
	c.identityMu.Lock()
	cancel := c.profileCancel
	c.profileCancel = nil
	c.identityMu.Unlock()
	if cancel != nil {
		cancel()
	}
}

func protocolProfile(profile profiles.Profile) protocol.Profile {
	out := protocol.Profile{
		ID:               profile.ID,
		Name:             profile.Name,
		CurrentDesktopID: profile.CurrentDesktopID,
		Revision:         int(profile.Revision),
	}
	if profile.LastUsedAt != "" {
		out.LastUsedAt = protocol.Ptr(profile.LastUsedAt)
	}
	return out
}

func (d *Daemon) protocolDesktop(desktop profiles.Desktop) (protocol.Desktop, error) {
	treeJSON := ""
	if !layouttree.LayoutEmpty(desktop.Tree) {
		encoded, err := layouttree.EncodeLayout(d.wireTree(desktop.Tree))
		if err != nil {
			return protocol.Desktop{}, err
		}
		treeJSON = encoded
	}
	out := protocol.Desktop{
		ID:           desktop.ID,
		ProfileID:    desktop.ProfileID,
		Name:         desktop.Name,
		Kind:         protocol.DesktopKind(desktop.Kind),
		OrderKey:     desktop.OrderKey,
		TreeJson:     treeJSON,
		ActivePaneID: desktop.ActivePaneID,
		Panes:        make([]protocol.DesktopPane, 0, len(desktop.Panes)),
		Revision:     int(desktop.Revision),
	}
	if desktop.ShortcutSlot != 0 {
		out.ShortcutSlot = protocol.Ptr(desktop.ShortcutSlot)
	}
	if desktop.Ephemeral {
		out.Ephemeral = protocol.Ptr(true)
	}
	if desktop.NarrowestCols != 0 {
		out.NarrowestCols = protocol.Ptr(desktop.NarrowestCols)
	}
	for _, pane := range desktop.Panes {
		wire := protocol.DesktopPane{
			PaneID:    pane.PaneID,
			DesktopID: desktop.ID,
			Kind:      protocol.LayoutPaneKind(pane.Kind),
			SessionID: pane.SessionID,
			RuntimeID: pane.RuntimeID,
			Title:     pane.Title,
		}
		out.Panes = append(out.Panes, wire)
	}
	return out, nil
}

func (d *Daemon) wireTree(tree layouttree.Node) layouttree.Node {
	for _, leaf := range layouttree.TileLeaves(tree) {
		if leaf.TileKind != string(layouttree.TileKindMarkdown) {
			continue
		}
		if document, err := d.markdownTileDocument(leaf.TileParams); err == nil {
			tree, _ = layouttree.UpdateTileParams(tree, leaf.TileID, d.wireTileParams(document))
		}
	}
	return tree
}

func (d *Daemon) protocolDesktops(desktops []profiles.Desktop) ([]protocol.Desktop, error) {
	out := make([]protocol.Desktop, 0, len(desktops))
	for _, desktop := range desktops {
		wire, err := d.protocolDesktop(desktop)
		if err != nil {
			return nil, err
		}
		out = append(out, wire)
	}
	return out, nil
}

func (d *Daemon) liveProtocolProfiles() ([]protocol.Profile, error) {
	live, err := d.store.ListProfiles(false)
	if err != nil {
		return nil, err
	}
	out := make([]protocol.Profile, 0, len(live))
	for _, profile := range live {
		out = append(out, protocolProfile(profile))
	}
	return out, nil
}

func (d *Daemon) scopeClientToProfile(client *wsClient, requestedProfileID string) {
	requested := strings.TrimSpace(requestedProfileID)
	if requested != "" {
		if profile, err := d.store.GetProfile(requested); err == nil && !profile.Deleted() {
			d.selectProfile(client, profile.ID)
			return
		}
	}
	if profile, err := d.store.MostRecentlyUsedProfile(); err == nil {
		d.selectProfile(client, profile.ID)
		return
	}
	d.selectProfile(client, "")
}

func (d *Daemon) sendInitialArrangement(client *wsClient, event *protocol.InitialStateMessage, stages *commandStages) {
	client.arrangementMu.Lock()
	defer client.arrangementMu.Unlock()
	shown, seq := d.fillInitialProfileState(client, event)
	client.gardenMu.Lock()
	defer client.gardenMu.Unlock()
	garden := d.gardenWindow(client.selectedProfile())
	event.Seeds = garden.withBodies()
	event.SeedsTotal = protocol.Ptr(garden.held.total)
	event.GardenBeds = d.gardenBedsForBroadcast(client.selectedProfile())
	event.GardenClosedCounts = garden.held.closedCounts
	stages.finish("build_arrangement_and_garden")
	data, err := json.Marshal(event)
	stages.finish("encode_initial_state")
	if err != nil {
		d.logf("initial state: encoding: %v", err)
		return
	}
	if d.sendOutbound(client, outboundMessage{kind: messageKindText, payload: data}) {
		client.shownTiles = shown
		client.arrangementSeq = seq
		client.gardenHeld = &garden.held
	}
	stages.finish("enqueue_initial_state")
}

func (d *Daemon) fillInitialProfileState(client *wsClient, event *protocol.InitialStateMessage) ([]desktopMarkdownTile, int64) {
	live, err := d.liveProtocolProfiles()
	if err != nil {
		var profileErr *profiles.Error
		if !errors.As(err, &profileErr) || profileErr.Code != profiles.CodeUnavailable {
			d.logf("initial state: listing profiles: %v", err)
		}
		return nil, 0
	}
	event.Profiles = live
	selected := client.selectedProfile()
	if selected == "" {
		return nil, 0
	}
	profile, desktops, seq, err := d.profileStore(selected).ArrangementSeq()
	if err != nil {
		d.logf("initial state: reading the arrangement of profile %s: %v, so the client starts on no profile", selected, err)
		d.selectProfile(client, "")
		return nil, 0
	}
	wire, err := d.protocolDesktops(desktops)
	if err != nil {
		d.logf("initial state: encoding the arrangement of profile %s: %v, so the client starts on no profile", selected, err)
		d.selectProfile(client, "")
		return nil, 0
	}
	event.SelectedProfileID = protocol.Ptr(selected)
	event.Desktops = wire
	return d.markdownTilesOnCurrentDesktop(profile, desktops), seq
}

func (d *Daemon) runProfileAction(client *wsClient, action, requestID string, run func() (profileActionOutcome, error)) {
	result := protocol.ProfileActionResultMessage{Event: protocol.EventProfileActionResult, RequestID: requestID, Action: action}
	fail := func(err error) {
		result.Error = protocol.Ptr(err.Error())
		code := protocol.ProfileErrorCodeInternal
		var profileErr *profiles.Error
		switch {
		case errors.As(err, &profileErr):
			code = protocol.ProfileErrorCode(profileErr.Code)
		default:
			d.logf("%s failed: %v", action, err)
		}
		result.ErrorCode = &code
		d.sendToClient(client, result)
	}
	if strings.TrimSpace(requestID) == "" {
		fail(profiles.Errorf(profiles.CodeInvalid, "%s needs a request_id", action))
		return
	}
	previousProfile := client.selectedProfile()
	client.holdArrangements()
	outcome, err := run()
	complete := func(err error) {
		pausepoint.At(pausepoint.ProfileActionRan)
		if err == nil && outcome.profile != nil {
			wire := protocolProfile(*outcome.profile)
			result.Profile = &wire
		}
		if err == nil {
			result.Desktops, err = d.protocolDesktops(outcome.desktops)
		}
		if err != nil {
			fail(err)
			d.releaseArrangements(client)
			return
		}
		if outcome.paneID != "" {
			result.PaneID = protocol.Ptr(outcome.paneID)
		}
		if outcome.closedSessionID != "" {
			result.ClosedSessionID = protocol.Ptr(outcome.closedSessionID)
		}
		result.Success = true
		if outcome.arranges {
			d.sendArrangement(client, requestID, outcome.moved)
		}
		if previousProfile != client.selectedProfile() {
			d.sendProfileSnapshots(client)
		}
		d.sendToClient(client, result)
		d.releaseArrangements(client)
		if outcome.publish != nil {
			outcome.publish()
		}
	}
	if err == nil && outcome.finish != nil {
		d.releaseArrangements(client)
		finish := func() {
			outcome, err = outcome.finish()
			client.holdArrangements()
			complete(err)
		}
		if !d.life.Go("finishProfileAction", finish) {
			finish()
		}
		return
	}
	complete(err)
}

func (c *wsClient) holdArrangements() {
	c.arrangementMu.Lock()
	defer c.arrangementMu.Unlock()
	c.arrangementsHeld++
}

func (d *Daemon) releaseArrangements(client *wsClient) {
	client.arrangementMu.Lock()
	client.arrangementsHeld--
	missed := client.arrangementsHeld == 0 && client.arrangementsMissed
	if missed {
		client.arrangementsMissed = false
	}
	client.arrangementMu.Unlock()
	if missed {
		d.sendArrangement(client, "", nil)
	}
}

func (d *Daemon) sendArrangement(client *wsClient, requestID string, moved []protocol.LeafMoved) {
	profileID := client.selectedProfile()
	if profileID == "" {
		return
	}
	message, data, delivery, ok := d.arrangementMessage(profileID, moved)
	if !ok {
		return
	}
	if requestID != "" {
		message.RequestID = protocol.Ptr(requestID)
		var err error
		if data, err = json.Marshal(message); err != nil {
			d.logf("arrangement answer: encoding profile %s: %v", profileID, err)
			return
		}
	}
	client.arrangementMu.Lock()
	defer client.arrangementMu.Unlock()
	if delivery.seq <= client.arrangementSeq || (requestID == "" && delivery.print == client.arrangementPrint) {
		return
	}
	outcome := d.wsHub.deliverArrangementLocked(client, outboundMessage{kind: messageKindText, payload: data}, delivery)
	if outcome.evicted {
		d.wsHub.forget(client)
	}
	if outcome.shownChanged {
		d.nudgeDesktopTileContent()
	}
}

func (d *Daemon) arrangementMessage(profileID string, moved []protocol.LeafMoved) (protocol.ProfileArrangementChangedMessage, []byte, *arrangementDelivery, bool) {
	profile, desktops, seq, err := d.store.ProfileArrangementSeq(profileID)
	if err != nil {
		d.logf("arrangement: reading profile %s: %v", profileID, err)
		return protocol.ProfileArrangementChangedMessage{}, nil, nil, false
	}
	wire, err := d.protocolDesktops(desktops)
	if err != nil {
		d.logf("arrangement: encoding profile %s: %v", profileID, err)
		return protocol.ProfileArrangementChangedMessage{}, nil, nil, false
	}
	message := protocol.ProfileArrangementChangedMessage{
		Event:       protocol.EventProfileArrangementChanged,
		Profile:     protocolProfile(profile),
		Desktops:    wire,
		MovedLeaves: moved,
	}
	data, err := json.Marshal(message)
	if err != nil {
		d.logf("arrangement: encoding profile %s: %v", profileID, err)
		return protocol.ProfileArrangementChangedMessage{}, nil, nil, false
	}
	print, err := arrangementPrint(message)
	if err != nil {
		d.logf("arrangement: encoding profile %s: %v", profileID, err)
		return protocol.ProfileArrangementChangedMessage{}, nil, nil, false
	}
	return message, data, &arrangementDelivery{shown: d.markdownTilesOnCurrentDesktop(profile, desktops), seq: seq, print: print}, true
}

func arrangementPrint(message protocol.ProfileArrangementChangedMessage) ([sha256.Size]byte, error) {
	message.Profile.LastUsedAt = nil
	data, err := json.Marshal(message)
	return sha256.Sum256(data), err
}

func (d *Daemon) publishArrangementChanged(profileID string) {
	d.publishArrangement(profileID, nil)
}

func (d *Daemon) publishArrangement(profileID string, moved []protocol.LeafMoved) {
	var payload any
	if len(moved) > 0 {
		payload = moved
	}
	d.publishFact(FactProfileArrangementChanged, profileID, payload)
	d.nudgeDesktopTileContent()
}

func (d *Daemon) desktopChanged(desktop profiles.Desktop) profileActionOutcome {
	return profileActionOutcome{
		desktops: []profiles.Desktop{desktop},
		arranges: true,
		publish: func() {
			d.publishArrangementChanged(desktop.ProfileID)
		},
	}
}

func (d *Daemon) registerProfileAndDesktopCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdProfileCreate, holdsClientThenQueues, servedInRecovery, d.handleProfileCreate)
	onApp(commands, protocol.CmdProfileRename, holdsClient, servedInRecovery, d.handleProfileRename)
	onApp(commands, protocol.CmdProfileDelete, holdsClient, servedInRecovery, d.handleProfileDelete)
	onApp(commands, protocol.CmdProfileSelect, holdsClient, servedInRecovery, d.handleProfileSelect)
	onApp(commands, protocol.CmdDesktopCreate, holdsClient, servedInRecovery, d.handleDesktopCreate)
	onApp(commands, protocol.CmdDesktopClose, holdsClientThenQueues, servedInRecovery, d.handleDesktopClose)
	onApp(commands, protocol.CmdDesktopRename, holdsClient, servedInRecovery, d.handleDesktopRename)
	onApp(commands, protocol.CmdDesktopSetOrder, holdsClient, servedInRecovery, d.handleDesktopSetOrder)
	onApp(commands, protocol.CmdDesktopReorder, holdsClient, servedInRecovery, d.handleDesktopReorder)
	onApp(commands, protocol.CmdDesktopSetCurrent, holdsClient, servedInRecovery, d.handleDesktopSetCurrent)
	onApp(commands, protocol.CmdDesktopSetActivePane, holdsClient, servedInRecovery, d.handleDesktopSetActivePane)
	onApp(commands, protocol.CmdDesktopShowSession, holdsClientThenQueues, servedInRecovery, d.handleDesktopShowSession)
	onApp(commands, protocol.CmdDesktopShowLeaf, holdsClient, servedInRecovery, d.handleDesktopShowLeaf)
	onApp(commands, protocol.CmdDesktopMoveLeaf, holdsClient, servedInRecovery, d.handleDesktopMoveLeaf)
	onApp(commands, protocol.CmdDesktopRemoveLeaf, holdsClient, servedInRecovery, d.handleDesktopRemoveLeaf)
	onApp(commands, protocol.CmdDesktopCloseTile, holdsClientThenQueues, refusedInRecovery, d.handleDesktopCloseTile)
	onApp(commands, protocol.CmdDesktopSetSplitRatio, holdsClient, servedInRecovery, d.handleDesktopSetSplitRatio)
	onApp(commands, protocol.CmdDesktopMoveInStack, holdsClient, servedInRecovery, d.handleDesktopMoveInStack)
	onApp(commands, protocol.CmdDesktopSetAccordion, holdsClient, servedInRecovery, d.handleDesktopSetAccordion)
	onApp(commands, protocol.CmdDesktopSetWantedCols, holdsClient, servedInRecovery, d.handleDesktopSetWantedCols)
	onApp(commands, protocol.CmdDesktopSetNarrowestCols, holdsClient, servedInRecovery, d.handleDesktopSetNarrowestCols)
	onApp(commands, protocol.CmdDesktopPopOutLeaf, holdsClient, servedInRecovery, d.handleDesktopPopOutLeaf)
	onApp(commands, protocol.CmdDesktopBringBackLeaf, holdsClient, servedInRecovery, d.handleDesktopBringBackLeaf)
}

func (d *Daemon) handleProfileCreate(client *wsClient, msg *protocol.ProfileCreateMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		profile, desktop, err := d.store.CreateProfile(msg.Name, FactProfileCreated)
		var chiefProfiles []string
		if err == nil {
			chiefProfiles = d.ensureChiefsDeferred()
		}
		return profileActionOutcome{profile: &profile, desktops: []profiles.Desktop{desktop}, publish: func() {
			d.notebookFoldersChanged()
			d.setUpModulesOf(profile.ID)
			d.announceCommitted()
			for _, profileID := range chiefProfiles {
				d.publishArrangementChanged(profileID)
			}
		}}, err
	})
}

func (d *Daemon) handleProfileRename(client *wsClient, msg *protocol.ProfileRenameMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		profile, err := d.store.RenameProfile(msg.ProfileID, msg.Name, int64(msg.ExpectedRevision), busFact(FactProfileRenamed, msg.ProfileID))
		return profileActionOutcome{profile: &profile, publish: func() {
			d.announceCommitted()
		}}, err
	})
}

func (d *Daemon) handleProfileDelete(client *wsClient, msg *protocol.ProfileDeleteMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		if err := d.profileDeleteRefusal(msg.ProfileID); err != nil {
			return profileActionOutcome{}, err
		}
		members, err := d.crewMembersWithHomes(msg.ProfileID)
		if err != nil {
			return profileActionOutcome{}, err
		}
		d.home.automationMu.Lock()
		deleted, closedAsks, err := d.store.DeleteProfile(msg.ProfileID, int64(msg.ExpectedRevision), members, store.DeleteProfileFacts{
			AskClosed:      FactAskClosed,
			PhonesChanged:  FactPhonesChanged,
			ProfileDeleted: FactProfileDeleted,
		})
		d.home.automationMu.Unlock()
		if err != nil {
			return profileActionOutcome{}, err
		}
		d.closeProfileSurfaces(deleted.ID)
		d.home.moduleFolders.forget(func(key moduleKey) bool { return key.profile == deleted.ID })
		d.stopProfileModulePrograms(deleted.ID)
		d.dropProfileModuleData(deleted.ID)
		if d.home.modules != nil {
			if err := d.home.modules.RemoveProfile(deleted.ID); err != nil {
				d.logf("delete profile %s: remove module folder: %v", deleted.ID, err)
			}
		}
		if d.dataRoot != "" {
			_ = os.RemoveAll(filepath.Join(d.dataRoot, "attachments", deleted.ID))
			_ = os.RemoveAll(filepath.Join(d.dataRoot, "quick-captures", deleted.ID))
		}
		d.cleanupDeletedProfileChatLogs(deleted.ID)
		d.forgetProfileWorktreeCreators(deleted.ID)
		d.reconcileDeletedProfileSavedCheckouts(deleted.ID)
		remaining, err := d.store.MostRecentlyUsedProfile()
		if err != nil {
			return profileActionOutcome{}, err
		}
		d.wsHub.ForEachClient(func(scoped *wsClient) {
			if scoped.selectedProfile() == deleted.ID {
				d.selectProfile(scoped, remaining.ID)
				if scoped != client {
					d.sendArrangement(scoped, "", nil)
					d.sendProfileSnapshots(scoped)
				}
			}
		})
		if link := d.cloudLink(); link != nil {
			link.ProfileRemoved(deleted.ID)
		}
		return profileActionOutcome{arranges: true, publish: func() {
			d.notebookFoldersChanged()
			d.cleanupClosedAsks(closedAsks)
			d.announceCommitted()
		}}, nil
	})
}

func (d *Daemon) cleanupDeletedProfileChatLogs(profileID string) {
	if d.store == nil || !fileExists(chatLogPath()) {
		return
	}
	sessions, err := d.store.ProfileSessionIDs(profileID)
	if err != nil {
		d.logf("delete profile %s: list sessions for chatlog cleanup: %v", profileID, err)
		return
	}
	if len(sessions) == 0 {
		return
	}
	log, err := d.chatLog()
	if err != nil {
		d.logf("delete profile %s: open chatlog for cleanup: %v", profileID, err)
		return
	}
	for _, sid := range sessions {
		if err := log.Remove(d.life.Context(), string(sid)); err != nil {
			d.logf("delete profile %s: remove chatlog %s: %v", profileID, sid, err)
		}
	}
}

func (d *Daemon) reconcileDeletedProfileSavedCheckouts(deletedProfileID string) {
	if d.store == nil {
		return
	}
	rows, err := d.store.SavedCheckouts("")
	if err != nil {
		d.logf("delete profile %s: list saved checkouts: %v", deletedProfileID, err)
		return
	}
	var owned []store.SavedCheckout
	for _, row := range rows {
		if row.Owner == deletedProfileID {
			owned = append(owned, row)
		}
	}
	if len(owned) == 0 {
		return
	}
	liveList, err := d.store.ListProfiles(false)
	if err != nil {
		d.logf("delete profile %s: list live profiles for saved checkouts: %v", deletedProfileID, err)
		return
	}
	liveProfiles := make(map[string]bool, len(liveList))
	for _, p := range liveList {
		if p.ID != "" && p.ID != deletedProfileID {
			liveProfiles[p.ID] = true
		}
	}
	uses, err := d.store.SessionDirectoryUses()
	if err != nil {
		d.logf("delete profile %s: read session directory uses for saved checkouts: %v", deletedProfileID, err)
		return
	}
	local := localMachine()
	type localUse struct {
		profile   string
		directory normalizedPath
	}
	var liveUses []localUse
	for _, use := range uses {
		if !liveProfiles[use.Profile] || !d.machineFor(use.Host).IsLocal() {
			continue
		}
		if dir := local.normalize(use.Directory); !dir.Empty() {
			liveUses = append(liveUses, localUse{profile: use.Profile, directory: dir})
		}
	}
	for _, session := range d.store.List("") {
		if !liveProfiles[session.ProfileID] || !d.runsHere(session) {
			continue
		}
		if dir := local.normalize(d.localDirectory(session)); !dir.Empty() {
			liveUses = append(liveUses, localUse{profile: session.ProfileID, directory: dir})
		}
	}
	now := d.clock.Wall()
	for _, row := range owned {
		root := local.normalize(row.Path)
		var survivors []string
		for _, use := range liveUses {
			if use.directory.AtOrBelow(root) && !slices.Contains(survivors, use.profile) {
				survivors = append(survivors, use.profile)
			}
		}
		var nextOwner string
		switch len(survivors) {
		case 0:
			continue
		case 1:
			nextOwner = survivors[0]
		default:
			nextOwner = ""
		}
		if err := d.store.SetSavedCheckoutOwner(row.Generation, nextOwner, now); err != nil {
			d.logf("delete profile %s: reassign saved checkout %s to %q: %v", deletedProfileID, row.Generation, nextOwner, err)
		}
	}
}

func (d *Daemon) handleProfileSelect(client *wsClient, msg *protocol.ProfileSelectMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		profile, err := d.store.SelectProfile(msg.ProfileID)
		if err != nil {
			return profileActionOutcome{}, err
		}
		d.selectProfile(client, profile.ID)
		return profileActionOutcome{arranges: true, publish: func() {
			d.publishArrangementChanged(profile.ID)
		}}, nil
	})
}

func (d *Daemon) handleDesktopCreate(client *wsClient, msg *protocol.DesktopCreateMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		profile, desktop, err := d.clientStore(client).CreateDesktop(protocol.Deref(msg.Name), protocol.Deref(msg.ShortcutSlot), msg.ShortcutSlot == nil)
		return d.desktopChanged(desktop).withProfile(profile), err
	})
}

func (d *Daemon) handleDesktopClose(client *wsClient, msg *protocol.DesktopCloseMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		ps := d.clientStore(client)
		desktop, err := ps.GetDesktop(msg.DesktopID)
		if err != nil {
			return profileActionOutcome{}, err
		}
		var protected []string
		for _, id := range d.sessionsEndedWith(desktop) {
			if err := d.sessionCloseError(id); err != nil {
				protected = append(protected, d.desktopSessionName(id)+": "+err.Error())
			}
		}
		if len(protected) > 0 {
			return profileActionOutcome{}, profiles.Errorf(profiles.CodeInvalid, "Cannot close desktop: move these protected sessions first: %s", strings.Join(protected, "; "))
		}
		var profile profiles.Profile
		var remote []profiles.Pane
		var failures []string
		d.coalesceSnapshots(func() {
			profile, err = ps.CloseDesktop(msg.DesktopID, int64(msg.ExpectedRevision))
			if err != nil {
				return
			}
			for _, tile := range desktop.Panes {
				if tile.SessionID == "" {
					continue
				}
				if d.sessionHost(tile.SessionID) != "" {
					remote = append(remote, tile)
					continue
				}
				if _, err := d.closeTile(client, tile); err != nil {
					failures = append(failures, d.desktopSessionName(tile.SessionID)+": "+err.Error())
				}
			}
			d.closeDesktopSurfaces(desktop)
			d.publishArrangementChanged(profile.ID)
		})
		if err != nil {
			return profileActionOutcome{}, err
		}
		answers := make(chan string, len(remote))
		for _, tile := range remote {
			name := d.desktopSessionName(tile.SessionID)
			d.offPumpInTerminalOrder(client, tile.RuntimeID, func() {
				failure := ""
				if _, err := d.closeTile(client, tile); err != nil {
					failure = name + ": " + err.Error()
				}
				answers <- failure
			})
		}
		finish := func() (profileActionOutcome, error) {
			for range remote {
				if failure := <-answers; failure != "" {
					failures = append(failures, failure)
				}
			}
			if len(failures) > 0 {
				return profileActionOutcome{}, profiles.Errorf(profiles.CodeInvalid, "Desktop closed; failed to close sessions: %s", strings.Join(failures, "; "))
			}
			profile, err := d.store.GetProfile(profile.ID)
			return profileActionOutcome{profile: &profile, arranges: true}, err
		}
		if len(remote) == 0 {
			return finish()
		}
		return profileActionOutcome{finish: finish}, nil
	})
}

func (d *Daemon) sessionsEndedWith(desktop profiles.Desktop) []protocol.SessionID {
	var shown []protocol.SessionID
	closing := map[protocol.SessionID][]harness.TerminalID{}
	for _, pane := range desktop.Panes {
		t := harness.TerminalID(pane.RuntimeID)
		if pane.SessionID == "" {
			continue
		}
		if _, seen := closing[pane.SessionID]; !seen {
			shown = append(shown, pane.SessionID)
		}
		closing[pane.SessionID] = append(closing[pane.SessionID], t)
	}
	return slices.DeleteFunc(shown, func(id protocol.SessionID) bool {
		ends := d.lockTerminalEnds(id)
		defer ends.unlock()
		return ends.othersRun(closing[id]...)
	})
}

func (d *Daemon) desktopSessionName(id protocol.SessionID) string {
	if pid, err := d.store.SessionProfileID(id); err == nil {
		if session := d.profileStore(pid).GetSession(id); session != nil && session.Label != "" {
			return session.Label + " (" + string(id) + ")"
		}
	}
	return string(id)
}

func (d *Daemon) handleDesktopRename(client *wsClient, msg *protocol.DesktopRenameMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		desktop, err := d.clientStore(client).RenameDesktop(msg.DesktopID, msg.Name)
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) handleDesktopReorder(client *wsClient, msg *protocol.DesktopReorderMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		desktop, err := d.clientStore(client).ReorderDesktop(msg.DesktopID, protocol.Deref(msg.PreviousDesktopID), protocol.Deref(msg.NextDesktopID))
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) handleDesktopSetOrder(client *wsClient, msg *protocol.DesktopSetOrderMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		ps := d.clientStore(client)
		desktops, err := ps.SetDesktopOrder(msg.DesktopIds)
		return profileActionOutcome{desktops: desktops, arranges: true, publish: func() {
			d.publishArrangementChanged(ps.ProfileID())
		}}, err
	})
}

func (d *Daemon) handleDesktopSetCurrent(client *wsClient, msg *protocol.DesktopSetCurrentMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		profile, err := d.clientStore(client).SetCurrentDesktop(msg.DesktopID)
		return profileActionOutcome{profile: &profile, arranges: true, publish: func() {
			d.publishArrangementChanged(profile.ID)
		}}, err
	})
}

func (d *Daemon) handleDesktopSetActivePane(client *wsClient, msg *protocol.DesktopSetActivePaneMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		profile, desktop, err := d.clientStore(client).SetActiveTile(msg.DesktopID, msg.PaneID)
		return d.desktopChanged(desktop).withProfile(profile), err
	})
}

func (d *Daemon) leafShown(client *wsClient, profile profiles.Profile, desktop profiles.Desktop, leafID string) profileActionOutcome {
	d.selectProfile(client, profile.ID)
	return d.desktopChanged(desktop).withProfile(profile).withPaneID(leafID)
}

func (d *Daemon) handleDesktopShowSession(client *wsClient, msg *protocol.DesktopShowSessionMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		var beside *launchPlacement
		if msg.BesideSessionID != nil {
			if beside = d.placementBeside(*msg.BesideSessionID); beside != nil {
				beside.focus = true
			}
		}
		return d.showSession(client, msg.SessionID, beside, func() {})
	})
}

func (d *Daemon) showSession(client *wsClient, sessionID protocol.SessionID, beside *launchPlacement, shown func()) (profileActionOutcome, error) {
	show := func() (profileActionOutcome, error) {
		profile, desktop, leafID, err := d.clientStore(client).ShowSession(sessionID)
		if err != nil {
			return profileActionOutcome{}, err
		}
		shown()
		return d.leafShown(client, profile, desktop, leafID), nil
	}
	if d.hidden(sessionID) && d.sessionHost(sessionID) != "" {
		answer := make(chan error, 1)
		d.inSessionOrder(client, sessionID, func() { answer <- d.showHidden(sessionID, beside) })
		return profileActionOutcome{finish: func() (profileActionOutcome, error) {
			if err := <-answer; err != nil {
				return profileActionOutcome{}, err
			}
			return show()
		}}, nil
	}
	if d.hidden(sessionID) {
		if err := d.showHidden(sessionID, beside); err != nil {
			return profileActionOutcome{}, err
		}
	}
	return show()
}

func (d *Daemon) handleDesktopShowLeaf(client *wsClient, msg *protocol.DesktopShowLeafMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		profile, desktop, leafID, err := d.clientStore(client).ShowTile(msg.DesktopID, msg.LeafID)
		if err != nil {
			return profileActionOutcome{}, err
		}
		return d.leafShown(client, profile, desktop, leafID), nil
	})
}

func layoutDirection(direction *protocol.LayoutSplitDirection) layouttree.Direction {
	if direction != nil && *direction == protocol.LayoutSplitDirectionHorizontal {
		return layouttree.DirectionHorizontal
	}
	return layouttree.DirectionVertical
}

func (d *Daemon) handleDesktopMoveLeaf(client *wsClient, msg *protocol.DesktopMoveLeafMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		direction, before := layoutDockEdge(protocol.Deref(msg.Edge))
		var dispatchers map[protocol.SessionID]protocol.SessionID
		if protocol.Deref(msg.WithDelegates) {
			dispatchers = d.liveDelegateDispatchers()
		}
		move, err := d.clientStore(client).MoveTileGroup(store.LeafMoveRequest{
			SourceDesktopID:    msg.SourceDesktopID,
			TargetDesktopID:    protocol.Deref(msg.TargetDesktopID),
			TargetShortcutSlot: protocol.Deref(msg.TargetShortcutSlot),
			UseActiveAnchor:    msg.Edge == nil,
			LeafID:             msg.LeafID,
			AnchorID:           protocol.Deref(msg.AnchorID),
			Direction:          direction,
			Before:             before,
			LeafShare:          protocol.Deref(msg.LeafShare),
			Activate:           msg.Activate == nil || *msg.Activate,
			WholeColumn:        protocol.Deref(msg.WholeColumn),
		}, dispatchers)
		changed := []profiles.Desktop{move.Source}
		if move.Target.ID != move.Source.ID {
			changed = append(changed, move.Target)
		}
		moved := leavesMoved(move)
		if err == nil {
			d.surfaceTilesMoved(moved)
		}
		return profileActionOutcome{desktops: changed, paneID: move.FinalLeafID, moved: moved, arranges: true, publish: func() {
			d.publishArrangement(move.Source.ProfileID, moved)
		}}, err
	})
}

func leavesMoved(move store.LeafMove) []protocol.LeafMoved {
	var moved []protocol.LeafMoved
	for _, leaf := range move.Moved {
		moved = append(moved, protocol.LeafMoved{FromDesktopID: move.Source.ID, FromLeafID: leaf.From, ToDesktopID: move.Target.ID, ToLeafID: leaf.To})
	}
	return moved
}

func layoutDockEdge(edge protocol.LayoutDockEdge) (layouttree.Direction, bool) {
	switch edge {
	case protocol.LayoutDockEdgeLeft:
		return layouttree.DirectionVertical, true
	case protocol.LayoutDockEdgeTop:
		return layouttree.DirectionHorizontal, true
	case protocol.LayoutDockEdgeBottom:
		return layouttree.DirectionHorizontal, false
	default:
		return layouttree.DirectionVertical, false
	}
}

func (d *Daemon) handleDesktopRemoveLeaf(client *wsClient, msg *protocol.DesktopRemoveLeafMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		desktop, err := d.removeTile(d.clientStore(client), desktopTileKey{desktopID: msg.DesktopID, tileID: msg.LeafID})
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) removeTile(ps store.ProfileStore, key desktopTileKey) (profiles.Desktop, error) {
	var closedSurfaceID string
	if before, err := ps.GetDesktop(key.desktopID); err == nil {
		if leaf, found := tileLeafByID(before.Tree, key.tileID); found && leaf.TileKind == string(layouttree.TileKindSurface) {
			if tile, err := parseSurfaceTileParams(leaf.TileParams); err == nil {
				closedSurfaceID = tile.Surface
			}
		}
	}
	desktop, err := ps.RemoveTile(key.desktopID, key.tileID)
	if err == nil {
		d.surfaceTileClosed(desktop.ProfileID, key.desktopID, key.tileID, closedSurfaceID)
	}
	return desktop, err
}

func (d *Daemon) handleDesktopCloseTile(client *wsClient, msg *protocol.DesktopCloseTileMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		ps := d.clientStore(client)
		desktop, err := ps.GetDesktop(msg.DesktopID)
		if err != nil {
			return profileActionOutcome{}, err
		}
		i := slices.IndexFunc(desktop.Panes, func(pane profiles.Pane) bool { return pane.PaneID == msg.TileID })
		if i < 0 {
			return profileActionOutcome{}, profiles.Errorf(profiles.CodeNotFound, "desktop %s has no terminal tile %s", msg.DesktopID, msg.TileID)
		}
		tile := desktop.Panes[i]
		if _, ok := d.routineChatOfSession(tile.SessionID); ok && d.botsRefusal() == nil {
			desktop, err := d.removeTile(ps, desktopTileKey{desktopID: msg.DesktopID, tileID: msg.TileID})
			return d.desktopChanged(desktop), err
		}
		closeTile := func() (profileActionOutcome, error) {
			closedSessionID, err := d.closeTile(client, tile)
			if err != nil {
				return profileActionOutcome{}, err
			}
			desktop, err := ps.GetDesktop(msg.DesktopID)
			return profileActionOutcome{
				desktops: []profiles.Desktop{desktop}, arranges: true, closedSessionID: closedSessionID,
			}, err
		}
		if d.sessionHost(tile.SessionID) == "" {
			return closeTile()
		}

		type closeResult struct {
			outcome profileActionOutcome
			err     error
		}
		answer := make(chan closeResult, 1)
		d.offPumpInTerminalOrder(client, tile.RuntimeID, func() {
			outcome, err := closeTile()
			answer <- closeResult{outcome, err}
		})
		return profileActionOutcome{finish: func() (profileActionOutcome, error) {
			result := <-answer
			return result.outcome, result.err
		}}, nil
	})
}

func (d *Daemon) closeTile(client *wsClient, tile profiles.Pane) (protocol.SessionID, error) {
	t := harness.TerminalID(tile.RuntimeID)
	if owner, shown := d.shownIn(t); shown {
		tile.SessionID = owner
	}
	if !d.closeTerminal(tile.SessionID, t) {
		d.detachSession(client, tile.RuntimeID)
		return "", nil
	}
	closing, err := d.beginSessionCloseAsUser(tile.SessionID, store.SessionClose{By: client.caller}, client)
	if err != nil {
		return "", err
	}
	d.finishSessionClose(tile.SessionID, closing)
	return tile.SessionID, nil
}

func (d *Daemon) handleDesktopSetSplitRatio(client *wsClient, msg *protocol.DesktopSetSplitRatioMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		desktop, err := d.clientStore(client).SetDesktopSplitRatio(msg.DesktopID, msg.SplitID, msg.Ratio)
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) handleDesktopMoveInStack(client *wsClient, msg *protocol.DesktopMoveInStackMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		desktop, err := d.clientStore(client).MoveTileInStack(msg.DesktopID, msg.LeafID, msg.Down)
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) handleDesktopSetWantedCols(client *wsClient, msg *protocol.DesktopSetWantedColsMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		desktop, err := d.clientStore(client).SetDesktopWantedWidth(msg.DesktopID, msg.LeafID, int(msg.Cols), int(msg.AreaCols))
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) handleDesktopSetAccordion(client *wsClient, msg *protocol.DesktopSetAccordionMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		desktop, err := d.clientStore(client).SetDesktopAccordion(msg.DesktopID, msg.LeafID, msg.On)
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) handleDesktopSetNarrowestCols(client *wsClient, msg *protocol.DesktopSetNarrowestColsMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		desktop, err := d.clientStore(client).SetDesktopNarrowestCols(msg.DesktopID, int(msg.Cols))
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) handleDesktopPopOutLeaf(client *wsClient, msg *protocol.DesktopPopOutLeafMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		frame := layouttree.TileWindow{X: msg.Frame.X, Y: msg.Frame.Y, Width: msg.Frame.Width, Height: msg.Frame.Height}
		desktop, err := d.clientStore(client).PopOutTile(msg.DesktopID, msg.LeafID, frame)
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) handleDesktopBringBackLeaf(client *wsClient, msg *protocol.DesktopBringBackLeafMessage) {
	d.runProfileAction(client, msg.Cmd, msg.RequestID, func() (profileActionOutcome, error) {
		desktop, err := d.clientStore(client).BringBackTile(msg.DesktopID, msg.LeafID)
		return d.desktopChanged(desktop), err
	})
}

func (d *Daemon) projectProfilesChanged() {
	d.projectSnapshot(protocol.EventProfilesChanged, func() {
		live, err := d.liveProtocolProfiles()
		if err != nil {
			d.logf("profiles snapshot: %v", err)
			return
		}
		d.wsHub.PublishGlobal(protocol.ProfilesChangedMessage{Event: protocol.EventProfilesChanged, Profiles: live})
	})
}

func (d *Daemon) projectProfileArrangementChanged(ev bus.Event) {
	if !d.wsHub.AnyClientMatches(func(client *wsClient) bool {
		return client.selectedProfile() == ev.Subject
	}) {
		return
	}
	var moved []protocol.LeafMoved
	if err := ev.Decode(&moved); err != nil {
		d.logf("arrangement projection: decoding the moved leaves of profile %s: %v", ev.Subject, err)
	}
	_, data, delivery, ok := d.arrangementMessage(ev.Subject, moved)
	if !ok {
		return
	}
	if d.wsHub.SendArrangementToMatchingClients(data, func(client *wsClient) bool {
		return client.selectedProfile() == ev.Subject
	}, delivery) {
		d.nudgeDesktopTileContent()
	}
}

type clientProfileSnapshot struct {
	name string
	send func(d *Daemon, client *wsClient, profileID string)
}

func clientProfileSnapshots() []clientProfileSnapshot {
	return []clientProfileSnapshot{
		{
			name: "sessions",
			send: func(d *Daemon, client *wsClient, profileID string) {
				d.sendToClient(client, &protocol.WebSocketEvent{
					Event:    protocol.EventSessionsUpdated,
					Sessions: d.sessionsForProfile(profileID, client.machineLink || d.enrollmentStatus().IsOutpost()),
				})
			},
		},
		{
			name: "crew",
			send: func(d *Daemon, client *wsClient, profileID string) {
				d.sendToClient(client, &protocol.CrewUpdatedMessage{
					Event:   protocol.EventCrewUpdated,
					Members: d.crewForProfile(profileID),
				})
			},
		},
		{
			name: "settings",
			send: func(d *Daemon, client *wsClient, profileID string) {
				d.sendToClient(client, &protocol.SettingsUpdatedMessage{
					Event:     protocol.EventSettingsUpdated,
					Settings:  d.settingsSnapshot(profileID),
					ProfileID: protocol.Ptr(profileID),
				})
			},
		},
		{
			name: "terminal_bindings",
			send: func(d *Daemon, client *wsClient, profileID string) {
				d.sendToClient(client, d.terminalBindingsSnapshot(profileID))
			},
		},
		{
			name: "garden",
			send: func(d *Daemon, client *wsClient, _ string) {
				d.sendGardenFull(client)
			},
		},
		{
			name: "asks",
			send: func(d *Daemon, client *wsClient, profileID string) {
				d.sendToClient(client, d.asksSnapshot(profileID, d.asks()))
			},
		},
		{
			name: "senders",
			send: func(d *Daemon, client *wsClient, profileID string) {
				d.sendToClient(client, d.sendersSnapshot(profileID))
			},
		},
		{
			name: "phones",
			send: func(d *Daemon, client *wsClient, profileID string) {
				d.sendToClient(client, d.phonesSnapshot(profileID))
			},
		},
		{
			name: "vents",
			send: func(d *Daemon, client *wsClient, profileID string) {
				d.sendToClient(client, d.ventsSnapshot(profileID))
			},
		},
		{
			name: "bots",
			send: func(d *Daemon, client *wsClient, profileID string) {
				d.sendToClient(client, d.botsSnapshot(profileID))
			},
		},
		{
			name: "notifications",
			send: func(d *Daemon, client *wsClient, profileID string) {
				d.sendToClient(client, d.notificationsUpdated(profileID))
			},
		},
		{
			name: "home_paths",
			send: func(d *Daemon, client *wsClient, profileID string) {
				if !d.home.Active() {
					return
				}
				if result, err := d.homePathsResult(profileID); err == nil {
					d.sendToClient(client, result)
				}
			},
		},
		{
			name: "modules",
			send: func(d *Daemon, client *wsClient, _ string) {
				d.sendModuleSources(client)
			},
		},
	}
}

func (d *Daemon) sendProfileSnapshots(client *wsClient) {
	profileID := client.selectedProfile()
	for _, snap := range clientProfileSnapshots() {
		snap.send(d, client, profileID)
	}
	if profileID != "" {
		for _, snap := range d.profileSnapshots {
			d.sendToClient(client, snap.Changed(profileID))
		}
	}
}
