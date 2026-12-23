package daemon

import "github.com/victorarias/attn/internal/protocol"

type CommandMetadata struct {
	BlocksDuringRecovery bool
	Log                  bool
}

func commandMetadata(blocksDuringRecovery bool, log bool) CommandMetadata {
	return CommandMetadata{
		BlocksDuringRecovery: blocksDuringRecovery,
		Log:                  log,
	}
}

var CommandMeta = map[string]CommandMetadata{

	protocol.CmdDropOutpostCopy:           commandMetadata(false, true),
	protocol.CmdJoinHome:                  commandMetadata(false, true),
	protocol.CmdHomeDialStatus:            commandMetadata(false, false),
	protocol.CmdRetryHome:                 commandMetadata(false, false),
	protocol.CmdUnregister:                commandMetadata(true, true),
	protocol.CmdState:                     commandMetadata(false, true),
	protocol.CmdHookNotification:          commandMetadata(false, true),
	protocol.CmdHookStopFailure:           commandMetadata(false, true),
	protocol.CmdHookCompaction:            commandMetadata(false, true),
	protocol.CmdSetSessionResumeID:        commandMetadata(false, true),
	protocol.CmdUpdateStatus:              commandMetadata(false, true),
	protocol.CmdUpdateRequest:             commandMetadata(false, true),
	protocol.CmdStartUpdate:               commandMetadata(false, true),
	protocol.CmdStageFleet:                commandMetadata(false, true),
	protocol.CmdSeedTransition:            commandMetadata(false, true),
	protocol.CmdRunCommand:                commandMetadata(false, true),
	protocol.CmdStop:                      commandMetadata(false, true),
	protocol.CmdFilesEdited:               commandMetadata(false, true),
	protocol.CmdBackgroundTaskStarted:     commandMetadata(false, true),
	protocol.CmdQuery:                     commandMetadata(false, true),
	protocol.CmdCallerSession:             commandMetadata(false, true),
	protocol.CmdSettleTurn:                commandMetadata(false, true),
	protocol.CmdSnoozeTurn:                commandMetadata(false, true),
	protocol.CmdWakeTurn:                  commandMetadata(false, true),
	protocol.CmdWaitSession:               commandMetadata(true, true),
	protocol.CmdCancelCountdown:           commandMetadata(false, true),
	protocol.CmdQueryPRs:                  commandMetadata(false, true),
	protocol.CmdCollapseRepo:              commandMetadata(false, true),
	protocol.CmdQueryRepos:                commandMetadata(false, true),
	protocol.CmdQueryAuthors:              commandMetadata(false, true),
	protocol.CmdSurfaceStream:             commandMetadata(false, true),
	protocol.CmdGetSettings:               commandMetadata(true, true),
	protocol.CmdInjectTestPR:              commandMetadata(false, true),
	protocol.CmdInjectTestSession:         commandMetadata(false, true),
	protocol.CmdReviewSent:                commandMetadata(false, true),
	protocol.CmdAskOpen:                   commandMetadata(false, true),
	protocol.CmdAskAmend:                  commandMetadata(false, true),
	protocol.CmdAskAnswer:                 commandMetadata(false, true),
	protocol.CmdAskDismiss:                commandMetadata(false, true),
	protocol.CmdAskFollowUp:               commandMetadata(false, true),
	protocol.CmdSenderPair:                commandMetadata(false, true),
	protocol.CmdSenderList:                commandMetadata(false, true),
	protocol.CmdSenderSessions:            commandMetadata(false, true),
	protocol.CmdSenderModelCall:           commandMetadata(false, true),
	protocol.CmdModelCallLog:              commandMetadata(false, true),
	protocol.CmdAttachSession:             commandMetadata(true, true),
	protocol.CmdDetachSession:             commandMetadata(true, true),
	protocol.CmdGetKittyImage:             commandMetadata(false, true),
	protocol.CmdPtyInput:                  commandMetadata(true, false),
	protocol.CmdTerminalPointerActivity:   commandMetadata(false, false),
	protocol.CmdTerminalFocus:             commandMetadata(false, false),
	protocol.CmdPtyResize:                 commandMetadata(true, true),
	protocol.CmdKillSession:               commandMetadata(true, true),
	protocol.CmdReloadSession:             commandMetadata(true, true),
	protocol.CmdOpenSentFiles:             commandMetadata(true, true),
	protocol.CmdMarkdownAnnotationsSubmit: commandMetadata(true, true),
	protocol.CmdSessionMessagesGet:        commandMetadata(false, true),
	protocol.CmdSessionAnnotationsSubmit:  commandMetadata(true, true),
	protocol.CmdTileShotWrite:             commandMetadata(false, false),
	protocol.CmdModuleFolderRead:          commandMetadata(false, false),
	protocol.CmdModuleFolderWrite:         commandMetadata(false, true),
	protocol.CmdRenameSession:             commandMetadata(false, true),
	protocol.CmdDocDefine:                 commandMetadata(false, true),
	protocol.CmdDocUndefine:               commandMetadata(false, true),
	protocol.CmdDocCollections:            commandMetadata(false, true),
	protocol.CmdDocPut:                    commandMetadata(false, true),
	protocol.CmdDocGet:                    commandMetadata(false, true),
	protocol.CmdDocDelete:                 commandMetadata(false, true),
	protocol.CmdDocQuery:                  commandMetadata(false, true),
	protocol.CmdDocCount:                  commandMetadata(false, true),
	protocol.CmdDocSubscribe:              commandMetadata(false, true),
}

func (d *Daemon) shouldLogWSCommand(cmd string) bool {
	if command := d.registry.app[cmd]; command != nil {
		return !command.unlogged
	}
	if meta, ok := CommandMeta[cmd]; ok {
		return meta.Log
	}
	if _, ok := d.clientCommands[cmd]; ok {
		return true
	}
	return true
}

func (d *Daemon) blocksDuringRecovery(cmd string) bool {
	if command := d.registry.app[cmd]; command != nil {
		return command.recovery == refusedInRecovery
	}
	if meta, ok := CommandMeta[cmd]; ok {
		return meta.BlocksDuringRecovery
	}
	if h, ok := d.clientCommands[cmd]; ok {
		return h.blocksDuringRecovery
	}
	return false
}
