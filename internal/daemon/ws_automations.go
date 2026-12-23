package daemon

import (
	"context"

	"github.com/victorarias/attn/internal/protocol"
)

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
	d.life.Go("handleAutomationSetEnabledWS", func() {
		ctx, cancel := context.WithTimeout(context.Background(), wsAutomationMutationTimeout)
		defer cancel()
		result := d.actionAutomationSetEnabled(ctx, msg, client.selectedProfile())
		d.sendToClient(client, result)
	})
}

func (d *Daemon) handleAutomationDeleteWS(client *wsClient, msg *protocol.AutomationDeleteMessage) {
	d.life.Go("handleAutomationDeleteWS", func() {
		ctx, cancel := context.WithTimeout(context.Background(), wsAutomationMutationTimeout)
		defer cancel()
		result := d.actionAutomationDelete(ctx, msg, client.selectedProfile(), "")
		d.sendToClient(client, result)
	})
}

func (d *Daemon) handleAutomationCleanupWS(client *wsClient, msg *protocol.AutomationCleanupMessage) {
	d.life.Go("handleAutomationCleanupWS", func() {
		ctx, cancel := context.WithTimeout(context.Background(), wsAutomationMutationTimeout)
		defer cancel()
		result := d.actionAutomationCleanup(ctx, msg, client.selectedProfile())
		d.sendToClient(client, result)
	})
}

func (d *Daemon) handleAutomationRunWS(client *wsClient, msg *protocol.AutomationRunMessage) {
	d.life.Go("handleAutomationRunWS", func() {
		result := d.actionAutomationRun(context.Background(), msg, client.selectedProfile())
		d.sendToClient(client, result)
	})
}

func (d *Daemon) handleAutomationApplyWS(client *wsClient, msg *protocol.AutomationApplyMessage) {
	d.life.Go("handleAutomationApplyWS", func() {
		ctx, cancel := context.WithTimeout(context.Background(), wsAutomationMutationTimeout)
		defer cancel()
		result := d.actionAutomationApply(ctx, msg, client.selectedProfile(), "")
		d.sendToClient(client, result)
	})
}

func (d *Daemon) handleAutomationValidateWS(client *wsClient, msg *protocol.AutomationValidateMessage) {
	d.life.Go("handleAutomationValidateWS", func() {
		result := d.actionAutomationValidate(msg, client.selectedProfile())
		d.sendToClient(client, result)
	})
}

func (d *Daemon) handleAutomationDefinitionGetWS(client *wsClient, msg *protocol.AutomationDefinitionGetMessage) {
	result := d.actionAutomationDefinitionGet(msg, client.selectedProfile())
	d.sendToClient(client, result)
}
