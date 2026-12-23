package daemon

import (
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) handleSeedTransitionWS(client *wsClient, msg *protocol.SeedTransitionMessage) {
	result := protocol.SeedTransitionResultMessage{
		Event:     protocol.EventSeedTransitionResult,
		RequestID: protocol.Deref(msg.RequestID),
	}
	fail := func(err error) {
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, result)
	}
	verb, err := garden.ParseVerb(msg.Verb)
	if err != nil {
		fail(err)
		return
	}
	ask, sessionID, err := d.seedTransitionAsk(msg, verb, client.caller)
	if err != nil {
		fail(err)
		return
	}
	if harvestWhenRequested(msg) {
		seed, doc, _, err := d.applyHarvestWhenRequest(msg, verb, ask, protocol.SessionID(sessionID))
		if err != nil {
			fail(err)
			return
		}
		wire := d.seedWire(seed, doc)
		result.Seed = &wire
		result.Success = true
		d.sendToClient(client, result)
		return
	}
	seed, doc, _, err := d.applySeedTransitionDetailed(
		msg.SeedID, verb, ask, protocol.Deref(msg.Comment))
	if err != nil {
		fail(err)
		return
	}
	wire := d.seedWire(seed, doc)

	result.Seed = &wire
	result.Success = true
	d.sendToClient(client, result)
}

func (d *Daemon) registerSeedCommands(commands *commandRegistry) {
	onSocketCall(commands, protocol.CmdSeedFileTransfer, servedInRecovery, d.handleSeedFileTransfer)
	onSocketCall(commands, protocol.CmdSeedAuthorization, servedInRecovery, d.handleSeedAuthorization)
	onSocketCall(commands, protocol.CmdSeedTransition, servedInRecovery, d.handleSeedTransition)
	onSocketCall(commands, protocol.CmdSeedNote, servedInRecovery, d.handleSeedNote)
	onSocketCall(commands, protocol.CmdSeedCheck, servedInRecovery, d.handleSeedCheck)
	onSocketCall(commands, protocol.CmdSeedSendToChief, servedInRecovery, d.handleSeedSendToChief)
	onApp(commands, protocol.CmdSeedTransition, func(client *wsClient, msg *protocol.SeedTransitionMessage) way {
		if harvestWhenRequested(msg) {
			return d.besideClientInOrderWhenRemote(protocol.Deref(msg.SourceSessionID))
		}
		return holdsClient(client, msg)
	}, servedInRecovery, d.handleSeedTransitionWS)
	onAppCall(commands, protocol.CmdGardenBedSave, besideClient, servedInRecovery, d.handleGardenBedSaveWS)
	onApp(commands, protocol.CmdSeedFileTransfer, besideClient, servedInRecovery, d.handleSeedFileTransferWS)
	onApp(commands, protocol.CmdSeedFileTarget, besideClient, servedInRecovery, d.handleSeedFileTarget)
	onApp(commands, protocol.CmdSeedResume, besideClient, servedInRecovery, d.handleSeedResume)
	onApp(commands, protocol.CmdSeedSendToChief, besideClient, servedInRecovery, d.handleSeedSendToChiefWS)
	onApp(commands, protocol.CmdSeedNote, holdsClient, servedInRecovery, d.handleSeedNoteWS)
	onApp(commands, protocol.CmdSeedAuthorization, holdsClient, servedInRecovery, d.handleSeedAuthorizationWS)
	onApp(commands, protocol.CmdSeedCheck, holdsClient, servedInRecovery, d.handleSeedCheckWS)
	onApp(commands, protocol.CmdSeedWaitEnd, besideClient, servedInRecovery, d.handleSeedWaitEndWS)
	onApp(commands, protocol.CmdSeedDocumentGet, holdsClient, servedInRecovery, d.handleSeedDocumentGet)
	onApp(commands, protocol.CmdGardenBedDelete, holdsClient, servedInRecovery, d.handleGardenBedDeleteWS)
	onApp(commands, protocol.CmdSeedBedSet, holdsClient, servedInRecovery, d.handleSeedBedSetWS)
	onAppCall(commands, protocol.CmdGardenSeedsPage, besideClient, servedInRecovery, d.handleGardenSeedsPage)
	onAppCall(commands, protocol.CmdGardenSearch, besideClient, servedInRecovery, d.handleGardenSearch)
	onAppCall(commands, protocol.CmdGardenSeedsLookup, besideClient, servedInRecovery, d.handleGardenSeedsLookup)
}

func (d *Daemon) handleSeedNoteWS(client *wsClient, msg *protocol.SeedNoteMessage) {
	result := protocol.SeedNoteResultMessage{
		Event:     protocol.EventSeedNoteResult,
		RequestID: protocol.Deref(msg.RequestID),
	}
	fail := func(err error) {
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, result)
	}
	authorSession := protocol.TrimID(protocol.Deref(msg.SourceSessionID))
	note, err := d.appendSeedNote(
		msg.SeedID,
		msg.Body,
		client.caller,
		protocol.Deref(msg.Kind),
		linkedDocumentFromProtocol(msg.Document),
		protocol.Deref(msg.Ring), authorSession,
	)
	if err != nil {
		fail(err)
		return
	}

	result.Note = &note
	result.Success = true
	d.sendToClient(client, result)
}
