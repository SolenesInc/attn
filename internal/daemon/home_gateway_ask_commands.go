package daemon

import (
	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

func (d *Daemon) homeGatewayAskCommandOpenLater(conn *homeGatewayConn, command homegateway.HomeGatewayAskCommandOpen) error {
	d.life.Go("homeGatewayAskCommandOpen", func() { d.homeGatewayAskCommandOpen(conn, command) })
	return nil
}

func (d *Daemon) homeGatewayAskCommandOpen(conn *homeGatewayConn, command homegateway.HomeGatewayAskCommandOpen) {
	result := homegateway.HomeGatewayAskCommandOpenResult{Event: "ask_command_open_result", RequestID: command.RequestID, AskID: command.AskID, Index: command.Index}
	msg := &protocol.SpawnSessionMessage{
		Cmd:       protocol.CmdSpawnSession,
		ID:        protocol.SessionID(uuid.NewString()),
		Agent:     protocol.AgentShellValue,
		ProfileID: conn.phone.ProfileID,
		Cols:      command.Cols,
		Rows:      command.Rows,
		Placement: &protocol.SessionPlacement{AskID: protocol.Ptr(command.AskID), AskCommand: protocol.Ptr(command.Index)},
	}
	placed, rejection := d.runSpawnPipelineReporting(msg, internalSpawnPolicy{userStarted: true, opener: conn})
	if rejection != nil {
		d.logf("asks: phone %s could not run block %d of ask %s: %v", conn.phone.PhoneID, command.Index, command.AskID, rejection.err)
		result.Error = protocol.Ptr(rejection.reason().Error())
		_ = homeGatewaySend(conn, result)
		return
	}
	session := placed.session
	if placed.shown != "" {
		session, result.Shown = placed.shown, protocol.Ptr(true)
	}
	result.TerminalID = optionalText(string(d.primaryTerminal(session)))
	if record := d.profileStore(conn.phone.ProfileID).GetSession(session); record != nil {
		result.Machine = protocol.Ptr(d.machineNamesByHost()[protocol.Deref(record.Host)])
		result.Path = protocol.Ptr(record.Directory)
	}
	_ = homeGatewaySend(conn, result)
}

func askCommandOpenUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayAskCommandOpenResult{Event: "ask_command_open_result", RequestID: to.RequestID, AskID: to.AskID, Error: &why}
}

func homeGatewayAskCommandBlocks(wire protocol.Ask, machines map[string]string) []homegateway.HomeGatewayAskCommandBlock {
	places := ask.Commands(wire)
	if len(wire.Commands) == 0 || len(places) != len(wire.Commands) {
		return nil
	}
	out := make([]homegateway.HomeGatewayAskCommandBlock, len(wire.Commands))
	for i, command := range wire.Commands {
		out[i] = homegateway.HomeGatewayAskCommandBlock{Index: command.Index, Machine: machines[places[i].Host], Path: places[i].Folder, Shell: command.Shell, Tail: command.Tail, File: command.File}
		for _, run := range command.Runs {
			out[i].Runs = append(out[i].Runs, homegateway.HomeGatewayAskCommandRun{Run: run.Run, Machine: run.Machine, State: homegateway.HomeGatewayAskCommandRunState(run.State), ExitCode: run.ExitCode, DurationMs: run.DurationMs, Why: run.Why})
		}
	}
	return out
}
