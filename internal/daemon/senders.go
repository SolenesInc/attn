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
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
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
		d.sendToClient(client, d.sendersSnapshot(client.selectedProfile()))
	}).quiet()
	onApp(commands, protocol.CmdSenderPairDecide, besideClient, servedInRecovery, d.handleSenderPairDecide)
	onApp(commands, protocol.CmdSenderUnpair, besideClient, servedInRecovery, d.handleSenderUnpairWS)
}

func (d *Daemon) sendersSnapshot(profileID string) protocol.SendersUpdatedMessage {
	senders, err := d.store.ForProfile(profileID).PairedSenders()
	if err != nil {
		d.logf("senders snapshot: %v", err)
		senders = []protocol.PairedSender{}
	}
	return protocol.SendersUpdatedMessage{Event: protocol.EventSendersUpdated, Request: d.pendingSenderPairing(), Senders: senders}
}

func (d *Daemon) projectSenders() {
	if d.wsHub == nil {
		return
	}
	d.projectSnapshot(snapshotSenders, func() {
		d.wsHub.PublishPerProfile(func(profileID string) (any, bool) {
			return d.sendersSnapshot(profileID), true
		})
	})
}

func (d *Daemon) handleSenderPair(call socketCall, msg *protocol.SenderPairMessage) {
	conn, caller, callerProfile := call.conn, call.caller, call.profile
	if caller != "" {
		d.sendError(conn, fmt.Sprintf("this pair request comes from the environment of attn session %s, and attn refuses those; run attn send pair from the program, outside attn", caller))
		return
	}
	if callerProfile != "" {
		d.sendError(conn, "this pair request comes from an attn session environment, and attn refuses those; run attn send pair from the program, outside attn")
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
		request: protocol.SenderPairingRequest{ID: uuid.NewString(), Name: name, Code: fmt.Sprintf("%04d", code.Int64()), RequestedAt: d.clock.Wall().UTC().Format(time.RFC3339Nano)},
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
		sender := store.PairedSender{PairedSender: protocol.PairedSender{ID: uuid.NewString(), Name: name, CreatedAt: d.clock.Wall().UTC().Format(time.RFC3339)}, ProfileID: decision.profileID}
		ps := d.profileStore(decision.profileID)
		if err := ps.AddPairedSender(sender, senderTokenHash(token), busFact(FactSendersChanged, "")); err != nil {
			d.sendError(conn, err.Error())
			return
		}
		committed = true
		if err := encoder.Encode(protocol.Response{Ok: true, PairedSenderToken: &protocol.PairedSenderToken{Sender: sender.PairedSender, Token: token}}); err != nil {
			if _, err := ps.RemovePairedSender(sender.ID, busFact(FactSendersChanged, "")); err != nil {
				d.logf("senders: %q left the pairing before its token arrived, and removing it failed: %v", name, err)
			}
			return
		}
		d.logf("senders: paired %q (%s) in profile %s", name, sender.ID, sender.ProfileID)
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
		taken, err := d.profileStore(profile.ID).PairedSenderNameTaken(pairing.request.Name)
		if err != nil {
			return err
		}
		if taken {
			return fmt.Errorf("profile %q already has a sender named %q; remove it from Paired senders, then allow again", profile.Name, pairing.request.Name)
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
		err = d.decideSenderPairing(msg.PairingID, senderPairingDecision{allow: msg.Allow, profileID: client.selectedProfile()})
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

func (d *Daemon) unpairSender(profile profiles.Profile, idOrName string) error {
	fact := busFact(FactSendersChanged, "")
	removed, err := d.profileStore(profile.ID).RemovePairedSender(strings.TrimSpace(idOrName), fact)
	if err != nil {
		return err
	}
	if !removed {
		return fmt.Errorf("profile %q has no paired sender named or with id %q; attn send senders lists them", profile.Name, idOrName)
	}
	d.logf("senders: unpaired %q from profile %s", idOrName, profile.ID)
	d.checkModelCallSpare()
	d.announceCommitted()
	return nil
}

func (d *Daemon) handleSenderUnpairWS(client *wsClient, msg *protocol.SenderUnpairMessage) {
	result := protocol.SenderUnpairResultMessage{Event: protocol.EventSenderUnpairResult, RequestID: protocol.Deref(msg.RequestID)}
	profile, err := d.resolveGardenProfile("", protocol.Deref(msg.ProfileID), client.selectedProfile())
	if err == nil {
		err = d.unpairSender(profile, msg.Sender)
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
	profile, err := d.resolveGardenProfile(caller, protocol.Deref(msg.ProfileID), callerProfile)
	var senders []protocol.PairedSender
	if err == nil {
		senders, err = d.profileStore(profile.ID).PairedSenders()
	}
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, PairedSenders: senders})
}

func (d *Daemon) handleSenderUnpair(call socketCall, msg *protocol.SenderUnpairMessage) {
	conn, caller, callerProfile := call.conn, call.caller, call.profile
	profile, err := d.resolveGardenProfile(caller, protocol.Deref(msg.ProfileID), callerProfile)
	if err == nil {
		err = d.unpairSender(profile, msg.Sender)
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
