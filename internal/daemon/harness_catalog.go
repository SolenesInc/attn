package daemon

import (
	"context"
	"sort"
	"strings"

	harnessapi "github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/modeltiers"
	"github.com/victorarias/attn/internal/protocol"
)

var installationOnWire = map[harnessapi.Installation]protocol.HarnessInstallation{
	harnessapi.Installed: protocol.HarnessInstallationInstalled,
	harnessapi.Missing:   protocol.HarnessInstallationMissing,
	harnessapi.Unknown:   protocol.HarnessInstallationChecking,
}

func (d *Daemon) harnessCatalog() []protocol.Harness {
	ctx := d.life.Context()
	catalog := []protocol.Harness{}
	for _, h := range d.harnesses() {
		catalog = append(catalog, harnessRecord(ctx, h))
	}
	sort.Slice(catalog, func(i, j int) bool { return catalog[i].ID < catalog[j].ID })
	return catalog
}

func harnessRecord(ctx context.Context, h harnessapi.Harness) protocol.Harness {
	record := protocol.Harness{ID: h.ID, Name: h.DisplayName}
	if hash := h.Logo.Hash(); hash != "" {
		record.Logo = protocol.Ptr(hash)
	}
	if provider := h.Provider; provider.ID != "" {
		record.Provider = &protocol.HarnessProvider{ID: provider.ID, Name: provider.Name}
		if hash := provider.Logo.Hash(); hash != "" {
			record.Provider.Logo = protocol.Ptr(hash)
		}
	}
	if h.Terminal != nil {
		record.Terminal = adapterRecord(ctx, h.Terminal)
	}
	if h.Chat != nil {
		record.Chat = adapterRecord(ctx, h.Chat)
	}
	return record
}

func adapterRecord(ctx context.Context, a harnessapi.Adapter) *protocol.HarnessAdapter {
	facts := a.Facts()
	health := a.Health(ctx)
	_, oneShot := harnessapi.As[harnessapi.OneShot](a)
	record := &protocol.HarnessAdapter{
		Offered:      health.Offered,
		Installation: installationOnWire[health.Installation],
		Options: protocol.HarnessOptions{
			Resume:                facts.Options.Resume,
			Yolo:                  facts.Options.Yolo,
			AutoApprove:           facts.Options.AutoApprove || facts.Options.AutoApproveUnreviewed,
			AutoApproveUnreviewed: facts.Options.AutoApproveUnreviewed,
			AutomationExecutable:  facts.Options.AutomationExecutable,
			InitialPrompt:         facts.Options.InitialPrompt,
			LaunchInstructions:    facts.Options.LaunchInstructions,
			ModelPin:              facts.Options.ModelPin,
			EffortPin:             facts.Options.EffortPin,
			Discovery:             facts.ModelDiscovery,
			ContextCap:            facts.Options.ContextCap,
			Advisor:               facts.Options.Advisor,
			ExecutableSetting:     facts.Executable.Default != "",
			OneShot:               oneShot,
			Activity:              facts.Activity,
			KeepsConversations:    keepsConversations(a),
		},
	}
	if effort := facts.Tiers[modeltiers.Light].Effort; effort != "" {
		record.ActivityEffort = protocol.Ptr(effort)
	}
	return record
}

func (d *Daemon) harnessCatalogMessage() protocol.HarnessCatalogMessage {
	return protocol.HarnessCatalogMessage{Event: protocol.EventHarnessCatalog, Harnesses: d.harnessCatalog()}
}

func (d *Daemon) projectHarnessCatalog() {
	d.projectSnapshot(snapshotHarnessCatalog, func() {
		d.wsHub.BroadcastValue(d.harnessCatalogMessage())
	})
}

func (d *Daemon) handleHarnessLogo(client *wsClient, msg *protocol.HarnessLogoMessage) {
	result := protocol.HarnessLogoResultMessage{Event: protocol.EventHarnessLogoResult, RequestID: msg.RequestID}
	hash := strings.TrimSpace(msg.Hash)
	for _, h := range d.harnesses() {
		for _, logo := range []harnessapi.Logo{h.Logo, h.Provider.Logo} {
			if hash != "" && logo.Hash() == hash {
				result.Success = true
				result.Logo = &protocol.HarnessLogo{View: logo.View, Body: logo.Body}
				d.sendToClient(client, result)
				return
			}
		}
	}
	result.Error = protocol.Ptr("no harness or provider has logo " + hash)
	d.sendToClient(client, result)
}
