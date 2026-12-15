package daemon

import (
	"context"
	"fmt"

	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) lifetime(sessionID protocol.SessionID) harness.Lifetime {
	agent, kind, lifetime := d.store.SessionLifetime(sessionID)
	if lifetime == harness.InServer && d.adapterOf(agent, kind).Facts().ServerTerminal == nil && kind != protocol.SessionKindChat {
		return harness.InTerminal
	}
	return lifetime
}

func (d *Daemon) serverOwns(sessionID protocol.SessionID) bool {
	agent, kind, lifetime := d.store.SessionLifetime(sessionID)
	return d.ownedByServer(agent, kind, lifetime)
}

func (d *Daemon) ownedByServer(agent string, kind harness.Kind, lifetime harness.Lifetime) bool {
	return lifetime == harness.InServer && d.adapterOf(agent, kind).Facts().Recovery == harness.ByServer
}

func (d *Daemon) terminalCarriesLaunch(sessionID protocol.SessionID) bool {
	return d.lifetime(sessionID) != harness.InServer
}

func (d *Daemon) conversationShowsInManyTerminals(sessionID protocol.SessionID) bool {
	return d.lifetime(sessionID) == harness.InServer
}

// monitorAnchor is the terminal a server session's monitor is keyed on: its server's terminal, or for a chat whose
// agent runs in no terminal, a name of its own.
func (d *Daemon) monitorAnchor(sessionID protocol.SessionID) (harness.TerminalID, bool) {
	agent, kind, lifetime := d.store.SessionLifetime(sessionID)
	session := d.store.Get(sessionID)
	if lifetime != harness.InServer {
		return "", false
	}
	anchor := d.adapterOf(agent, kind).Facts().ServerTerminal
	if anchor == nil && kind == protocol.SessionKindChat {
		return harness.ChatAnchor(sessionID), true
	}
	if anchor == nil {
		return "", false
	}
	if session == nil {
		return "", true
	}
	return anchor(session.ProfileID), true
}

func (d *Daemon) admitConversation(session *protocol.Session, conversation string) error {
	if err := d.heldInOtherKind(session.ID, session.Kind, conversation); err != nil {
		return err
	}
	if !d.serverOwns(session.ID) {
		return nil
	}
	return d.adapterOf(session.Agent, session.Kind).Conversations().Admit(harness.ConversationRef{Harness: harness.ID(session.Agent), Session: session.ID, Profile: session.ProfileID, Host: protocol.Deref(session.Host), ID: conversation, Lifetime: harness.InServer})
}

// heldInOtherKind refuses conversation to session, of kind, while an open session of the other kind holds it: a
// conversation is open in one kind of session at a time. A chat holds the harness sessions its log keeps, parked ones
// too.
func (d *Daemon) heldInOtherKind(session protocol.SessionID, kind harness.Kind, conversation string) error {
	if conversation == "" {
		return nil
	}
	for _, holder := range append(d.store.OpenSessionsHolding(conversation), d.chatsHolding(conversation)...) {
		if s := d.store.Get(holder); s != nil && holder != session && s.Kind != kind {
			return protocol.Refuse(protocol.RefusalConflict, "conversation %s is open in %s; close it there before opening it in a %s session", conversation, sessionOfKind(s), kind)
		}
	}
	return nil
}

func sessionOfKind(s *protocol.Session) string {
	if s.Kind == harness.Chat {
		return fmt.Sprintf("chat %s on %s", s.ID, s.Agent)
	}
	return fmt.Sprintf("terminal session %s of %s", s.ID, s.Agent)
}

func (d *Daemon) released(agent, profile string) {
	for _, a := range d.harnessOf(agent).Adapters() {
		a.Released(profile)
	}
}

func (d *Daemon) serverConversation(sessionID protocol.SessionID) string {
	if d.lifetime(sessionID) != harness.InServer {
		return ""
	}
	return d.store.GetSessionConversation(sessionID).NativeID
}

// chat reports whether a session is a chat, which no terminal ever runs.
func (d *Daemon) chat(session *protocol.Session) bool {
	return session != nil && session.Kind == protocol.SessionKindChat
}

func (d *Daemon) paneKind(session *protocol.Session) profiles.PaneKind {
	if d.chat(session) {
		return profiles.PaneKindChat
	}
	return profiles.PaneKindAgent
}

func (d *Daemon) hidden(sessionID protocol.SessionID) bool {
	if len(d.terminals().Of(harness.SessionID(sessionID))) > 0 {
		return false
	}
	if _, placed, err := d.store.SessionPlacement(sessionID); err == nil && placed {
		return false
	}
	return d.store.Get(sessionID) != nil && d.serverConversation(sessionID) != ""
}

func (d *Daemon) forgetProgramStatus(sessionID protocol.SessionID) {
	d.updateEvidence(sessionID, nil, func(e *sessionmonitor.Evidence) {
		e.Heartbeat = nil
		e.ClearProgramStatus()
	})
}

func (d *Daemon) keepsWhenLeft(sessionID protocol.SessionID) bool {
	return d.serverConversation(sessionID) != ""
}

func (d *Daemon) linkRenamed(sessionID protocol.SessionID, label string) {
	if _, err := Call[struct{}](context.Background(), d.router(), protocol.LinkRenameMessage{Cmd: protocol.CmdLinkRename, SessionID: sessionID, Label: label}); err != nil {
		d.logf("link rename: session=%s: %v", sessionID, err)
	}
}

func (d *Daemon) mirrorLabel(sessionID protocol.SessionID) {
	if session := d.store.Get(sessionID); session != nil && !store.SessionLabelIsPlaceholder(session.Label, session.Directory, session.ID) {
		d.linkRenamed(session.ID, session.Label)
	}
}

func (d *Daemon) decorateSessionHidden(clone *protocol.Session) {
	clone.Hidden = nil
	if d.hidden(clone.ID) {
		clone.Hidden = protocol.Ptr(true)
	}
}

func (d *Daemon) decorateLedgerEntriesHidden(entries []protocol.SessionLedgerEntry) {
	for i := range entries {
		d.decorateLedgerEntryHidden(&entries[i])
	}
}

func (d *Daemon) decorateLedgerEntryHidden(entry *protocol.SessionLedgerEntry) {
	if protocol.Deref(entry.ClosedAt) == "" && d.hidden(entry.ID) {
		entry.Hidden = protocol.Ptr(true)
	}
}

func (d *Daemon) serverHolder(profile, host, conversation string) protocol.SessionID {
	sessionID := d.store.OpenSessionHoldingOnHost(profile, d.machineFor(host).ID(), conversation)
	if sessionID == "" || d.lifetime(sessionID) != harness.InServer {
		return ""
	}
	return sessionID
}

func (d *Daemon) spawnShowing(sessionID protocol.SessionID, cols, rows int) (*protocol.SpawnSessionMessage, internalSpawnPolicy, error) {
	session := d.store.Get(sessionID)
	intent, ok := d.store.LaunchIntent(sessionID)
	conversation := d.serverConversation(sessionID)
	if session == nil || !ok || conversation == "" {
		return nil, internalSpawnPolicy{}, fmt.Errorf("session %s holds no linked conversation to show", sessionID)
	}
	start, err := checkout.AdmitRecorded(string(session.ID), d.admissionMachine(session.Host), session.Directory)
	if err != nil {
		return nil, internalSpawnPolicy{}, err
	}
	spawn, policy := buildStoredIntentSpawn(session, intent, start, cols, rows)
	spawn.ResumeSessionID = protocol.Ptr(conversation)
	policy.launchPlacement = &launchPlacement{direction: layouttree.DirectionVertical}
	policy.userStarted = true
	return spawn, policy, nil
}

// showChat gives a chat no pane shows a pane; its conversation already runs on its server.
func (d *Daemon) showChat(sessionID protocol.SessionID, beside *launchPlacement) error {
	release := d.acquireSpawnLock(sessionID)
	defer release()
	session := d.store.Get(sessionID)
	if session == nil || !d.hidden(sessionID) {
		return nil
	}
	if beside == nil {
		beside = &launchPlacement{direction: layouttree.DirectionVertical}
	}
	return d.placeAnnouncing(session, beside, nil, FactSessionReregistered).err
}

func (d *Daemon) showHidden(sessionID protocol.SessionID, beside *launchPlacement) error {
	if d.chat(d.store.Get(sessionID)) {
		return d.resumeAsMember(sessionID, func() error { return d.showChat(sessionID, beside) })
	}
	spawn, policy, err := d.spawnShowing(sessionID, 80, 24)
	if err != nil {
		return err
	}
	if beside != nil {
		policy.launchPlacement = beside
	}
	policy.onlyIfHidden = true
	return d.resumeAsMember(sessionID, func() error {
		if rejection := d.runSpawnPipeline(spawn, policy); rejection != nil {
			return fmt.Errorf("show session %s: %w", sessionID, rejection.reason())
		}
		return nil
	})
}
