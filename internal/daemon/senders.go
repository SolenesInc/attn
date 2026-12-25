package daemon

import (
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math/big"
	"net"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

type senderPairing struct {
	request protocol.SenderPairingRequest
	allowed chan senderPairingDecision
}

type senderPairingDecision struct {
	allow     bool
	profileID string
}

type senderPairings struct {
	mu      sync.Mutex
	pending *senderPairing
}

func senderTokenHash(token string) string {
	sum := sha256.Sum256([]byte(token))
	return hex.EncodeToString(sum[:])
}

func normalizeClientKind(kind *protocol.ClientKind, defaultKind string) (string, error) {
	if kind == nil || *kind == "" {
		return defaultKind, nil
	}
	switch *kind {
	case protocol.ClientKindSender, protocol.ClientKindMcp:
		return string(*kind), nil
	default:
		return "", fmt.Errorf("unknown client kind %q; expected %q or %q", *kind, protocol.ClientKindSender, protocol.ClientKindMcp)
	}
}

func clientToPairedSender(c store.Client) protocol.PairedSender {
	sender := protocol.PairedSender{
		ID:        c.ID,
		Name:      c.Name,
		CreatedAt: c.CreatedAt,
		Kind:      protocol.Ptr(protocol.ClientKind(c.Kind)),
	}
	if c.LastUsedAt != "" {
		sender.LastUsedAt = protocol.Ptr(c.LastUsedAt)
	}
	return sender
}

const relayedScope = "relayed:"

func (d *Daemon) externalMCPURL() string {
	port := config.WSPort()
	if d.httpListener != nil {
		if _, p, err := net.SplitHostPort(d.httpListener.Addr().String()); err == nil && p != "" {
			port = p
		}
	}
	return "http://127.0.0.1:" + port + "/v1/mcp"
}

func (d *Daemon) pendingSenderPairing() *protocol.SenderPairingRequest {
	d.home.senders.mu.Lock()
	defer d.home.senders.mu.Unlock()
	if d.home.senders.pending == nil {
		return nil
	}
	request := d.home.senders.pending.request
	return &request
}

func (d *Daemon) registerSenderCommands(commands *commandRegistry) {
	onSocketCall(commands, protocol.CmdSenderPair, servedInRecovery, d.handleSenderPair)
	onSocketCall(commands, protocol.CmdSenderList, servedInRecovery, d.handleSenderList)
	onSocketCall(commands, protocol.CmdSenderUnpair, servedInRecovery, d.handleSenderUnpair)
	onSocket(commands, protocol.CmdSenderSessions, servedInRecovery, d.handleSenderSessions)
	onSocketCall(commands, protocol.CmdModelCallLog, servedInRecovery, d.handleModelCallLog)
	onSocketCall(commands, protocol.CmdModelCosts, servedInRecovery, d.handleModelCosts)
	onSocket(commands, protocol.CmdSenderModelCall, servedInRecovery, d.handleSenderModelCall)
	onApp(commands, protocol.CmdSendersGet, besideClient, servedInRecovery, func(client *wsClient, _ *protocol.SendersGetMessage) {
		d.sendToClient(client, d.sendersSnapshot(client.selectedProfile(), client.relayedFrom() != ""))
	}).quiet()
	onApp(commands, protocol.CmdSenderPairDecide, besideClient, servedInRecovery, d.handleSenderPairDecide)
	onApp(commands, protocol.CmdSenderUnpair, besideClient, servedInRecovery, d.handleSenderUnpairWS)
}

func (d *Daemon) sendersSnapshot(profileID string, relayed bool) protocol.SendersUpdatedMessage {
	clients, err := d.profileStore(profileID).Clients("")
	senders := make([]protocol.PairedSender, 0, len(clients))
	if err != nil {
		d.logf("senders snapshot: %v", err)
	} else {
		for _, c := range clients {
			senders = append(senders, clientToPairedSender(c))
		}
	}
	snapshot := protocol.SendersUpdatedMessage{
		Event:   protocol.EventSendersUpdated,
		Request: d.pendingSenderPairing(),
		Senders: senders,
	}
	if d.on(setting.ExternalMCPEnabled) && d.enrollmentStatus().IsHome() && !relayed {
		snapshot.McpURL = protocol.Ptr(d.externalMCPURL())
	}
	return snapshot
}

func (d *Daemon) projectSenders() {
	if d.wsHub == nil {
		return
	}
	d.projectSnapshot(snapshotSenders, func() {
		d.wsHub.PublishPerScope(func(client *wsClient) string {
			if client.machineLink {
				return ""
			}
			profileID := client.selectedProfile()
			if profileID != "" && client.relayedFrom() != "" {
				return relayedScope + profileID
			}
			return profileID
		}, func(scope string) (any, bool) {
			profileID, relayed := strings.CutPrefix(scope, relayedScope)
			return d.sendersSnapshot(profileID, relayed), true
		})
	})
}

func pairCommand(msg *protocol.SenderPairMessage) string {
	if protocol.Deref(msg.Kind) == protocol.ClientKindMcp {
		return "attn client pair"
	}
	return "attn send pair"
}

func (d *Daemon) handleSenderPair(call socketCall, msg *protocol.SenderPairMessage) {
	conn, caller, callerProfile := call.conn, call.caller, call.profile
	if caller != "" {
		d.sendError(conn, fmt.Sprintf("this pair request comes from the environment of attn session %s, and attn refuses those; run %s from the program, outside attn", caller, pairCommand(msg)))
		return
	}
	kind, err := normalizeClientKind(msg.Kind, string(protocol.ClientKindSender))
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	if callerProfile != "" {
		d.sendError(conn, fmt.Sprintf("this pair request comes from an attn session environment, and attn refuses those; run %s from the program, outside attn", pairCommand(msg)))
		return
	}
	name := strings.TrimSpace(msg.Name)
	if name == "" {
		d.sendError(conn, "sender_pair needs a name")
		return
	}
	code, err := rand.Int(rand.Reader, big.NewInt(10000))
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	pairing := &senderPairing{
		request: protocol.SenderPairingRequest{
			ID:          uuid.NewString(),
			Name:        name,
			Kind:        protocol.Ptr(protocol.ClientKind(kind)),
			Code:        fmt.Sprintf("%04d", code.Int64()),
			RequestedAt: d.clock.Wall().UTC().Format(time.RFC3339Nano),
		},
		allowed: make(chan senderPairingDecision, 1),
	}
	d.home.senders.mu.Lock()
	if waiting := d.home.senders.pending; waiting != nil {
		d.home.senders.mu.Unlock()
		d.sendError(conn, fmt.Sprintf("%q is already waiting for the user to allow or deny it, and attn asks about one program at a time; ask again after the user answers", waiting.request.Name))
		return
	}
	d.home.senders.pending = pairing
	d.home.senders.mu.Unlock()
	committed := false
	defer func() {
		d.home.senders.mu.Lock()
		if d.home.senders.pending == pairing {
			d.home.senders.pending = nil
		}
		d.home.senders.mu.Unlock()
		if committed {
			d.announceCommitted()
			return
		}
		d.publishFact(FactSendersChanged, "", nil)
	}()
	d.publishFact(FactSendersChanged, "", nil)
	encoder := json.NewEncoder(conn)
	if err := encoder.Encode(protocol.Response{Ok: true, SenderPairing: &pairing.request}); err != nil {
		return
	}
	closed := make(chan struct{})
	goTransport(func() {
		_, _ = io.Copy(io.Discard, conn)
		close(closed)
	})
	select {
	case decision := <-pairing.allowed:
		if !decision.allow {
			d.sendError(conn, fmt.Sprintf("the user denied pairing %q", name))
			return
		}
		token := rand.Text() + rand.Text()
		client := store.Client{
			ID:        uuid.NewString(),
			ProfileID: decision.profileID,
			Name:      name,
			Kind:      kind,
			CreatedAt: d.clock.Wall().UTC().Format(time.RFC3339),
		}
		ps := d.profileStore(decision.profileID)
		if err := ps.AddClient(client, senderTokenHash(token), busFact(FactSendersChanged, "")); err != nil {
			d.sendError(conn, err.Error())
			return
		}
		committed = true
		if err := encoder.Encode(protocol.Response{Ok: true, PairedSenderToken: &protocol.PairedSenderToken{Sender: clientToPairedSender(client), Token: token}}); err != nil {
			if _, err := ps.DeleteClient(client.ID, busFact(FactSendersChanged, "")); err != nil {
				d.logf("senders: %q left the pairing before its token arrived, and deleting it failed: %v", name, err)
			}
			return
		}
		d.logf("senders: paired %s %q (%s) in profile %s", kind, name, client.ID, client.ProfileID)
		d.checkModelCallSpare()
	case <-closed:
	case <-d.life.Done():
	}
}

func (d *Daemon) decideSenderPairing(pairingID string, decision senderPairingDecision) error {
	d.home.senders.mu.Lock()
	defer d.home.senders.mu.Unlock()
	pairing := d.home.senders.pending
	if pairing == nil || pairing.request.ID != pairingID {
		return fmt.Errorf("pairing %s is no longer waiting; the program may have stopped asking", pairingID)
	}
	if decision.allow {
		profile, err := d.store.LiveProfile(decision.profileID)
		if err != nil {
			return err
		}
		taken, err := d.profileStore(profile.ID).ClientNameTaken(pairing.request.Name)
		if err != nil {
			return err
		}
		if taken {
			noun := "a sender"
			if protocol.Deref(pairing.request.Kind) == protocol.ClientKindMcp {
				noun = "an MCP client"
			}
			return fmt.Errorf("profile %q already has %s named %q; revoke it from Clients, then allow again", profile.Name, noun, pairing.request.Name)
		}
	}
	d.home.senders.pending = nil
	pairing.allowed <- decision
	return nil
}

func (d *Daemon) handleSenderPairDecide(client *wsClient, msg *protocol.SenderPairDecideMessage) {
	result := protocol.SenderPairDecideResultMessage{Event: protocol.EventSenderPairDecideResult, RequestID: msg.RequestID}
	err := errors.New("only the authenticated attn app can allow or deny a sender")
	if client.isTrustedAppClient() {
		activeProfile := client.selectedProfile()
		if msg.Allow && msg.ExpectedProfileID != nil && *msg.ExpectedProfileID != "" && *msg.ExpectedProfileID != activeProfile {
			err = fmt.Errorf("active profile changed from %s to %s; review the pairing request for the active profile and decide again", *msg.ExpectedProfileID, activeProfile)
		} else {
			err = d.decideSenderPairing(msg.PairingID, senderPairingDecision{allow: msg.Allow, profileID: activeProfile})
		}
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

func (d *Daemon) unpairClient(profile profiles.Profile, idOrName, kind string, all bool) error {
	fact := busFact(FactSendersChanged, "")
	if all {
		count, err := d.profileStore(profile.ID).RevokeAllClients(kind, fact)
		if err != nil {
			return err
		}
		d.logf("senders: revoked %d %s client(s) from profile %s", count, kindLabel(kind), profile.ID)
		d.checkModelCallSpare()
		d.announceCommitted()
		return nil
	}
	removed, err := d.profileStore(profile.ID).RevokeClient(strings.TrimSpace(idOrName), kind, fact)
	if err != nil {
		return err
	}
	if !removed {
		switch kind {
		case string(protocol.ClientKindSender):
			return fmt.Errorf("profile %q has no paired sender named or with id %q; attn send senders lists them", profile.Name, idOrName)
		case string(protocol.ClientKindMcp):
			return fmt.Errorf("profile %q has no MCP client named or with id %q", profile.Name, idOrName)
		default:
			return fmt.Errorf("profile %q has no client named or with id %q", profile.Name, idOrName)
		}
	}
	d.logf("senders: unpaired %q from profile %s", idOrName, profile.ID)
	d.checkModelCallSpare()
	d.announceCommitted()
	return nil
}

func kindLabel(kind string) string {
	if kind == "" {
		return "live"
	}
	return kind
}

func (d *Daemon) handleSenderUnpairWS(client *wsClient, msg *protocol.SenderUnpairMessage) {
	result := protocol.SenderUnpairResultMessage{Event: protocol.EventSenderUnpairResult, RequestID: protocol.Deref(msg.RequestID)}
	err := errors.New("only the authenticated attn app can revoke a client")
	if client.isTrustedAppClient() {
		kind, kindErr := normalizeClientKind(msg.Kind, "")
		err = kindErr
		activeProfile := client.selectedProfile()
		requestedProfile := strings.TrimSpace(protocol.Deref(msg.ProfileID))
		all := protocol.Deref(msg.All)
		if err == nil && all && requestedProfile == "" {
			err = errors.New("revoking all clients requires profile_id")
		}
		if err == nil && requestedProfile != "" && requestedProfile != activeProfile {
			err = fmt.Errorf("active profile changed from %s to %s; review the clients list for the active profile and try again", requestedProfile, activeProfile)
		}
		var profile profiles.Profile
		if err == nil {
			profile, err = d.store.LiveProfile(activeProfile)
		}
		if err == nil {
			err = d.unpairClient(profile, msg.Sender, kind, all)
		}
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

func (d *Daemon) requirePairedSender(token string) (*store.PairedSender, error) {
	if strings.TrimSpace(token) == "" {
		return nil, errors.New("sending as the user needs a paired sender's token; pair this program once with attn send pair --name <name>, which the user allows in the attn app")
	}
	sender, err := d.store.UsePairedSender(senderTokenHash(strings.TrimSpace(token)), d.clock.Wall())
	if err != nil {
		return nil, err
	}
	if sender == nil {
		return nil, errors.New("the sender token matches no paired sender; it was unpaired or never allowed. Pair again with attn send pair --name <name>")
	}
	return sender, nil
}

func (d *Daemon) senderProfile(sender *store.PairedSender, requested string) (string, error) {
	if requested == "" || requested == sender.ProfileID {
		return sender.ProfileID, nil
	}
	return "", fmt.Errorf("sender %q is paired with profile %s and cannot send to profile %s; pair it again from the app with profile %s selected", sender.Name, d.profileLabel(sender.ProfileID), d.profileLabel(requested), d.profileLabel(requested))
}

func (d *Daemon) profileLabel(id string) string {
	if profile, err := d.store.LiveProfile(id); err == nil {
		return fmt.Sprintf("%q (%s)", profile.Name, profile.ID)
	}
	return id
}

func (d *Daemon) handleSenderList(call socketCall, msg *protocol.SenderListMessage) {
	conn, caller, callerProfile := call.conn, call.caller, call.profile
	kind, err := normalizeClientKind(msg.Kind, "")
	var profile profiles.Profile
	if err == nil {
		profile, err = d.resolveGardenProfile(caller, protocol.Deref(msg.ProfileID), callerProfile)
	}
	var clients []store.Client
	if err == nil {
		clients, err = d.profileStore(profile.ID).Clients(kind)
	}
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	senders := make([]protocol.PairedSender, 0, len(clients))
	for _, c := range clients {
		senders = append(senders, clientToPairedSender(c))
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, PairedSenders: senders})
}

func (d *Daemon) handleSenderUnpair(call socketCall, msg *protocol.SenderUnpairMessage) {
	conn, caller, callerProfile := call.conn, call.caller, call.profile
	kind, err := normalizeClientKind(msg.Kind, "")
	var profile profiles.Profile
	if err == nil {
		profile, err = d.resolveGardenProfile(caller, protocol.Deref(msg.ProfileID), callerProfile)
	}
	if err == nil {
		err = d.unpairClient(profile, msg.Sender, kind, protocol.Deref(msg.All))
	}
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	d.sendOK(conn)
}

func (d *Daemon) handleSenderSessions(conn net.Conn, msg *protocol.SenderSessionsMessage) {
	sender, err := d.requirePairedSender(msg.SenderToken)
	var ps store.ProfileStore
	var focused map[protocol.SessionID]string
	if err == nil {
		ps = d.profileStore(sender.ProfileID)
		focused, err = ps.SessionFocusTimes()
	}
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	sessions := []protocol.SenderSession{}
	for _, session := range ps.ListSessions("") {
		if !sessionReadsInboxDoorbells(session) {
			continue
		}
		listed := protocol.SenderSession{ID: session.ID, Label: session.Label, Agent: session.Agent, State: session.State, Host: session.Host}
		if session.Host != nil {
			listed.HostLabel = protocol.Ptr(d.outpostName(*session.Host))
		}
		if at, ok := focused[session.ID]; ok {
			listed.LastFocusedAt = protocol.Ptr(at)
		}
		sessions = append(sessions, listed)
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, SenderSessions: sessions})
}

func (d *Daemon) noteTerminalFocus(terminal protocol.TerminalID) {
	session := d.terminals().owner(terminal)
	if session == "" {
		return
	}
	profileID, err := d.store.SessionProfileID(session)
	if err != nil {
		return
	}
	if err := d.profileStore(profileID).RecordSessionFocus(session, d.clock.Wall()); err != nil {
		d.logf("session focus: %s: %v", session, err)
	}
}
