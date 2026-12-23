package daemon

import (
	"context"

	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) registerAutomationCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdAutomationSetEnabled, besideClient, servedInRecovery, d.handleAutomationSetEnabledWS)
	onAppCall(commands, protocol.CmdAutomationApply, besideClient, servedInRecovery, d.handleAutomationApplyWS)
	onApp(commands, protocol.CmdAutomationValidate, besideClient, servedInRecovery, d.handleAutomationValidateWS)
	onApp(commands, protocol.CmdAutomationDelete, besideClient, servedInRecovery, d.handleAutomationDeleteWS)
	onApp(commands, protocol.CmdAutomationCleanup, besideClient, servedInRecovery, d.handleAutomationCleanupWS)
	onApp(commands, protocol.CmdAutomationRun, besideClient, servedInRecovery, d.handleAutomationRunWS)
	onApp(commands, protocol.CmdAutomationDefinitionsGet, holdsClient, servedInRecovery, d.handleAutomationDefinitionsGetWS)
	onApp(commands, protocol.CmdAutomationDefinitionGet, holdsClient, servedInRecovery, d.handleAutomationDefinitionGetWS)
	onApp(commands, protocol.CmdAutomationRunsGet, holdsClient, servedInRecovery, d.handleAutomationRunsGetWS)
	onApp(commands, protocol.CmdAutomationSchedulePreview, holdsClient, servedInRecovery, d.handleAutomationSchedulePreviewWS)
	onApp(commands, protocol.CmdAutomationStatesGet, besideClient, servedInRecovery, d.handleAutomationStatesGet).quiet()
	onApp(commands, protocol.CmdAutomationVersionsGet, besideClient, servedInRecovery, d.handleAutomationVersionsGet).quiet()
}

func (d *Daemon) handleAutomationDefinitionsGetWS(client *wsClient, msg *protocol.AutomationDefinitionsGetMessage) {
	result := d.actionAutomationDefinitionsGet(msg, client.selectedProfile())
	d.sendToClient(client, result)
}

func (d *Daemon) handleAutomationSchedulePreviewWS(client *wsClient, msg *protocol.AutomationSchedulePreviewMessage) {
	d.sendToClient(client, d.actionAutomationSchedulePreview(msg))
}

func (d *Daemon) handleAutomationRunsGetWS(client *wsClient, msg *protocol.AutomationRunsGetMessage) {
	result := d.actionAutomationRunsGet(msg, client.selectedProfile())
	d.sendToClient(client, result)
}

func (d *Daemon) handleAutomationSetEnabledWS(client *wsClient, msg *protocol.AutomationSetEnabledMessage) {
	ctx, cancel := context.WithTimeout(context.Background(), wsAutomationMutationTimeout)
	defer cancel()
	result := d.actionAutomationSetEnabled(ctx, msg, client.selectedProfile())
	d.sendToClient(client, result)
}

func (d *Daemon) handleAutomationDeleteWS(client *wsClient, msg *protocol.AutomationDeleteMessage) {
	ctx, cancel := context.WithTimeout(context.Background(), wsAutomationMutationTimeout)
	defer cancel()
	result := d.actionAutomationDelete(ctx, msg, client.selectedProfile(), "")
	d.sendToClient(client, result)
}

func (d *Daemon) handleAutomationCleanupWS(client *wsClient, msg *protocol.AutomationCleanupMessage) {
	ctx, cancel := context.WithTimeout(context.Background(), wsAutomationMutationTimeout)
	defer cancel()
	result := d.actionAutomationCleanup(ctx, msg, client.selectedProfile())
	d.sendToClient(client, result)
}

func (d *Daemon) handleAutomationRunWS(client *wsClient, msg *protocol.AutomationRunMessage) {
	result := d.actionAutomationRun(context.Background(), msg, client.selectedProfile())
	d.sendToClient(client, result)
}

func (d *Daemon) handleAutomationApplyWS(call appCall, msg *protocol.AutomationApplyMessage) {
	msg.ProfileID = protocol.Ptr(call.profile)
	ctx, cancel := context.WithTimeout(context.Background(), wsAutomationMutationTimeout)
	defer cancel()
	result := d.actionAutomationApply(ctx, msg, call.client.selectedProfile(), "")
	d.sendToClient(call.client, result)
}

func (d *Daemon) handleAutomationValidateWS(client *wsClient, msg *protocol.AutomationValidateMessage) {
	result := d.actionAutomationValidate(msg, client.selectedProfile())
	d.sendToClient(client, result)
}

func (d *Daemon) handleAutomationDefinitionGetWS(client *wsClient, msg *protocol.AutomationDefinitionGetMessage) {
	result := d.actionAutomationDefinitionGet(msg, client.selectedProfile())
	d.sendToClient(client, result)
}
