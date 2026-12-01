package daemon

import (
	"errors"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type placementOutcome struct {
	session   protocol.SessionID
	desktopID string
	paneID    string
	err       error
	launch    launchCompletion
}

type launchPlacement struct {
	desktopID    string
	anchorPaneID string
	direction    layouttree.Direction
	focus        bool
	kind         string
	itemID       string
	reopen       bool
	addsTerminal bool
	askID        string
	moveCheck    string
	chatSignIn   protocol.ChatSignInPlace
	// terminal is the one the launch runs in, recorded on the pane it gets.
	terminal harness.TerminalID
}

func (p *launchPlacement) holder() terminalHolder {
	if p == nil {
		return terminalHolder{}
	}
	return terminalHolder{ask: p.askID, moveCheck: p.moveCheck, chatSignIn: p.chatSignIn}
}

func (p *launchPlacement) targetDesktop(profile profiles.Profile) string {
	if p.desktopID != "" {
		return p.desktopID
	}
	return profile.CurrentDesktopID
}

func requestedLaunchPlacement(requested *protocol.SessionPlacement) *launchPlacement {
	if requested == nil {
		return nil
	}
	placement := &launchPlacement{
		desktopID:    strings.TrimSpace(protocol.Deref(requested.DesktopID)),
		anchorPaneID: strings.TrimSpace(protocol.Deref(requested.AnchorPaneID)),
		direction:    layoutDirection(requested.Direction),
		askID:        strings.TrimSpace(protocol.Deref(requested.AskID)),
		moveCheck:    strings.TrimSpace(protocol.Deref(requested.MoveCheck)),
	}
	if signIn := requested.ChatSignIn; signIn != nil {
		placement.chatSignIn = protocol.ChatSignInPlace{Agent: strings.TrimSpace(signIn.Agent), Provider: strings.TrimSpace(signIn.Provider)}
	}
	return placement
}

func checkChatSignInPlacement(placement *launchPlacement, isShell bool) error {
	signIn := placement.chatSignIn
	if signIn.Agent == "" || signIn.Provider == "" {
		return protocol.Refuse(protocol.RefusalInvalidInput, "placement rule: chat_sign_in names the agent whose server signs in and the provider it signs in to; name both")
	}
	if placement.askID != "" || placement.moveCheck != "" || placement.desktopID != "" || placement.anchorPaneID != "" {
		return protocol.Refuse(protocol.RefusalInvalidInput, "placement rule: the sign-in to %s of %s holds the terminal in place of a pane, so name no ask_id, move_check, desktop_id or anchor_pane_id beside chat_sign_in", signIn.Provider, signIn.Agent)
	}
	if !isShell {
		return protocol.Refuse(protocol.RefusalInvalidInput, "placement rule: a chat sign-in holds only a shell; place an agent on a desktop")
	}
	return nil
}

func checkMoveCheckPlacement(placement *launchPlacement, isShell bool, host string) error {
	if placement.askID != "" || placement.desktopID != "" || placement.anchorPaneID != "" {
		return protocol.Refuse(protocol.RefusalInvalidInput, "placement rule: the %s check of a home move holds the terminal in place of a pane, so name no ask_id, desktop_id or anchor_pane_id beside move_check", placement.moveCheck)
	}
	if !isShell {
		return protocol.Refuse(protocol.RefusalInvalidInput, "placement rule: a home move check holds only a shell; place an agent on a desktop")
	}
	if host == "" {
		return protocol.Refuse(protocol.RefusalInvalidInput, "placement rule: a home move check holds a shell on the move's target; name that machine as the host")
	}
	return nil
}

func (d *Daemon) checkAskPlacement(profile profiles.Profile, placement *launchPlacement, isShell bool) error {
	if placement.desktopID != "" || placement.anchorPaneID != "" {
		return protocol.Refuse(protocol.RefusalInvalidInput, "placement rule: ask %s holds the terminal in place of a pane, so name no desktop_id or anchor_pane_id beside ask_id", placement.askID)
	}
	if !isShell {
		return protocol.Refuse(protocol.RefusalInvalidInput, "placement rule: an ask holds only a shell; place an agent on a desktop")
	}
	notOpen := protocol.Refuse(protocol.RefusalWrongState, "placement rule: ask %s is not open in profile %q, so it cannot hold a terminal", placement.askID, profile.Name)
	stored, err := d.store.GetOpenAsk(placement.askID)
	if errors.Is(err, store.ErrAskNotOpen) {
		return notOpen
	}
	if err != nil {
		return err
	}
	shown, err := d.readAsk(stored)
	if err != nil {
		return err
	}
	if !askShownIn(profile.ID, shown.profileID) {
		return notOpen
	}
	return nil
}

func (d *Daemon) liveLaunchProfile(profileID string) (profiles.Profile, error) {
	profileID = strings.TrimSpace(profileID)
	if profileID == "" {
		return profiles.Profile{}, errors.New("missing profile_id: every agent belongs to a profile")
	}
	return d.store.LiveProfile(profileID)
}

func (d *Daemon) requestedOrRecentProfile(profileID string) (profiles.Profile, error) {
	if strings.TrimSpace(profileID) == "" {
		return d.store.MostRecentlyUsedProfile()
	}
	return d.liveLaunchProfile(profileID)
}

func (d *Daemon) checkLaunchPlacement(profile profiles.Profile, placement *launchPlacement) error {
	if placement == nil || placement.kind != "" || placement.reopen {
		return nil
	}
	desktop, err := d.store.LaunchDesktop(profile.ID, placement.desktopID)
	if placement.desktopID != "" && profiles.IsNotFound(err) {
		return nil
	}
	if err != nil {
		return err
	}
	if placement.anchorPaneID != "" && !layouttree.HasLeaf(desktop.Tree, placement.anchorPaneID) {
		return fmt.Errorf("anchor leaf %q does not belong to desktop %s", placement.anchorPaneID, desktop.ID)
	}
	return nil
}

func (d *Daemon) placeAnnouncing(session *protocol.Session, placement *launchPlacement, requester *wsClient, announced string) placementOutcome {
	if requester != nil {
		requester.holdArrangements()
		defer d.releaseArrangements(requester)
	}
	placed, arranged := d.storeLaunchPlacement(session, placement)
	if placed.err != nil {
		return placed
	}
	if announced != "" {
		d.publishFact(announced, string(session.ID), nil)
	}
	if arranged != "" {
		d.publishArrangementChanged(arranged)
	}
	if requester != nil && placed.paneID != "" {
		d.sendArrangement(requester, string(session.ID), nil)
	}
	return placed
}

func (d *Daemon) placeLaunchedSession(session *protocol.Session, placement *launchPlacement) placementOutcome {
	return d.placeAnnouncing(session, placement, nil, "")
}

func (d *Daemon) storeLaunchPlacement(session *protocol.Session, placement *launchPlacement) (placementOutcome, string) {
	if placement == nil {
		return placementOutcome{}, ""
	}
	kind := d.paneKind(session)
	if kind == profiles.PaneKindChat && placement.holder().holds() {
		return placementOutcome{err: fmt.Errorf("session %s is a chat, which has no terminal an ask, a move check or a chat sign-in could hold", session.ID)}, ""
	}
	if placement.chatSignIn != (protocol.ChatSignInPlace{}) {
		err := d.store.PlaceInChatSignIn(session.ID, placement.terminal, placement.chatSignIn)
		if err != nil {
			d.logf("%v", err)
		}
		return placementOutcome{err: err}, ""
	}
	if placement.moveCheck != "" {
		err := d.store.PlaceInMoveCheck(session.ID, placement.terminal, placement.moveCheck)
		if err != nil {
			d.logf("%v", err)
		}
		return placementOutcome{err: err}, ""
	}
	if placement.askID != "" {
		err := d.store.PlaceInAsk(session.ID, placement.terminal, placement.askID)
		if errors.Is(err, store.ErrAskNotOpen) {
			err = fmt.Errorf("ask %s closed before it could hold the terminal of session %s", placement.askID, session.ID)
		}
		if err != nil {
			d.logf("%v", err)
		}
		return placementOutcome{err: err}, ""
	}
	var desktop profiles.Desktop
	var paneID string
	var err error
	if placement.kind != "" || placement.reopen {
		desktop, paneID, err = d.store.PlaceBackgroundSession(session.ID, kind, placement.terminal, placement.kind, placement.itemID, placement.reopen)
	} else {
		desktop, paneID, err = d.store.PlaceLaunchedSession(store.SessionPlacementRequest{
			DesktopID:    placement.desktopID,
			SessionID:    session.ID,
			Kind:         kind,
			RuntimeID:    placement.terminal,
			AnchorPaneID: placement.anchorPaneID,
			Direction:    placement.direction,
			Title:        session.Label,
			Status:       profiles.PaneStatusReady,
			Focus:        placement.focus,
			AddsTerminal: placement.addsTerminal,
		})
	}
	if err != nil {
		err = fmt.Errorf("cannot place session %s in profile %s: placing it on desktop %q beside pane %q failed: %w",
			session.ID, session.ProfileID, placement.desktopID, placement.anchorPaneID, err)
		d.logf("%v", err)
		return placementOutcome{err: err}, ""
	}
	return placementOutcome{desktopID: desktop.ID, paneID: paneID}, desktop.ProfileID
}

func (d *Daemon) announceUnplacement(sessionID protocol.SessionID) func() {
	placement, placed, err := d.store.SessionPlacement(sessionID)
	if err != nil || !placed {
		return func() {}
	}
	return func() {
		if _, stillPlaced, err := d.store.SessionPlacement(sessionID); err == nil && !stillPlaced {
			d.publishArrangementChanged(placement.ProfileID)
		}
	}
}

func (d *Daemon) placementBeside(sessionID protocol.SessionID) *launchPlacement {
	placement, placed, err := d.store.SessionPlacement(sessionID)
	if err != nil {
		d.logf("reading the placement of session %s: %v", sessionID, err)
		return nil
	}
	if !placed {
		return nil
	}
	return &launchPlacement{desktopID: placement.DesktopID, anchorPaneID: placement.PaneID, direction: layouttree.DirectionVertical}
}

// resolveDesktopRef names a desktop of profile by digit, name or id; an id on
// another profile is refused naming both profiles.
func (d *Daemon) resolveDesktopRef(profile profiles.Profile, ref string) (profiles.Desktop, error) {
	_, desktops, err := d.store.ProfileArrangement(profile.ID)
	if err != nil {
		return profiles.Desktop{}, fmt.Errorf("read the desktops of profile %q: %w", profile.Name, err)
	}
	desktop, resolveErr := profiles.ResolveDesktopRef(profile, desktops, ref)
	if resolveErr == nil {
		return desktop, nil
	}
	elsewhere, err := d.store.GetDesktop(strings.TrimSpace(ref))
	if err != nil || elsewhere.ProfileID == profile.ID {
		return profiles.Desktop{}, resolveErr
	}
	owner, err := d.store.GetProfile(elsewhere.ProfileID)
	if err != nil {
		return profiles.Desktop{}, resolveErr
	}
	return profiles.Desktop{}, profiles.Errorf(profiles.CodeCrossProfile, "desktop %s belongs to profile %q, not profile %q; %s",
		elsewhere.ID, owner.Name, profile.Name, profiles.DesktopDirectory(profile, desktops))
}

// resolveDesktopTarget names the desktop a ref addresses, including a numbered
// desktop the store will create when it is missing.
func (d *Daemon) resolveDesktopTarget(profile profiles.Profile, ref string) (string, error) {
	desktop, err := d.resolveDesktopRef(profile, ref)
	if numbered := profiles.NumberedDesktopRef(profile.ID, ref); numbered != "" && profiles.IsNotFound(err) {
		return numbered, nil
	}
	return desktop.ID, err
}

func (d *Daemon) callerProfile(callerSessionID protocol.SessionID) (profiles.Profile, error) {
	callerSessionID = protocol.TrimID(callerSessionID)
	if callerSessionID == "" {
		return d.store.MostRecentlyUsedProfile()
	}
	profileID, err := d.store.SessionProfileID(callerSessionID)
	if err != nil {
		return profiles.Profile{}, fmt.Errorf("resolve the profile of calling session %s: %w", callerSessionID, err)
	}
	return d.liveLaunchProfile(profileID)
}
