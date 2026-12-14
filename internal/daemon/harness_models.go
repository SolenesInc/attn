package daemon

import (
	"context"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/delegationprefs"
	harnessapi "github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/modeltiers"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

const harnessModelDiscoveryTimeout = time.Minute

type harnessModelCatalog struct {
	Models       []protocol.HarnessModel `json:"models"`
	Detail       string                  `json:"detail"`
	TierDefaults protocol.TierDefaults   `json:"tier_defaults"`
}

type harnessDiscovery struct {
	Catalog harnessModelCatalog
	Err     error
}

func (d *Daemon) loadHarnessModels(ctx context.Context, harness string, kind harnessapi.Kind, refresh bool) (catalog harnessModelCatalog, cached bool, err error) {
	if err := ctx.Err(); err != nil {
		return harnessModelCatalog{}, false, err
	}
	if err := delegationprefs.ValidateSelection(delegationprefs.Selection{Harness: harness}, true); err != nil {
		return harnessModelCatalog{}, false, err
	}
	a := d.adapterOf(harness, kind)
	key := harness + "\x00" + string(kind) + "\x00" + d.setting(executableSetting(harness, kind))
	if refresh {
		d.harnessModelCatalogs.Delete(key)
		d.harnessModelQueries.Forget(key)
	}
	if stored, ok := d.harnessModelCatalogs.Load(key); ok {
		entry := stored.(harnessDiscovery)
		return entry.Catalog, true, entry.Err
	}
	flight := d.harnessModelQueries.DoChan(key, func() (any, error) {
		var entry harnessDiscovery
		if !d.life.Do("harness model discovery", func() {
			if stored, ok := d.harnessModelCatalogs.Load(key); ok {
				entry = stored.(harnessDiscovery)
				return
			}
			reachable := a.Health(d.life.Context()).Installation != harnessapi.Missing
			entry.Catalog, entry.Err = d.queryHarnessModels(harness, a)
			if reachable {
				d.harnessModelCatalogs.Store(key, entry)
			}
		}) {
			return nil, errDaemonStopping
		}
		return entry, nil
	})
	select {
	case <-ctx.Done():
		return harnessModelCatalog{}, false, ctx.Err()
	case result := <-flight:
		if result.Err != nil {
			return harnessModelCatalog{}, false, result.Err
		}
		entry := result.Val.(harnessDiscovery)
		return entry.Catalog, false, entry.Err
	}
}

func (d *Daemon) queryHarnessModels(id string, a harnessapi.Adapter) (harnessModelCatalog, error) {
	ctx, cancel := context.WithTimeout(d.life.Context(), harnessModelDiscoveryTimeout)
	defer cancel()
	models, err := a.Models(ctx)
	if err != nil {
		return harnessModelCatalog{}, err
	}
	result := harnessModelCatalog{Models: []protocol.HarnessModel{}, Detail: models.Detail}
	listed := map[string]bool{}
	var repeated []string
	for _, m := range models.List {
		if m.Harness != id || strings.TrimSpace(m.ID) == "" {
			return harnessModelCatalog{}, fmt.Errorf("model discovery returned an invalid identity")
		}
		if listed[m.ID] {
			repeated = append(repeated, m.ID)
			continue
		}
		listed[m.ID] = true
		if err := delegationprefs.ValidateSelection(delegationprefs.Selection{Harness: id, Model: m.ID}, true); err != nil {
			return harnessModelCatalog{}, err
		}
		if m.EffortSupport != "supported" && m.EffortSupport != "unsupported" {
			m.EffortSupport = protocol.ModelCapabilitySupportUnknown
		}
		if m.Access != "supported" && m.Access != "unsupported" {
			m.Access = protocol.ModelCapabilitySupportUnknown
		}
		if m.OneShot != "supported" && m.OneShot != "unsupported" {
			m.OneShot = protocol.ModelCapabilitySupportUnknown
		}
		if m.EffortLevels == nil {
			m.EffortLevels = []string{}
		}
		result.Models = append(result.Models, m)
	}
	if len(repeated) > 0 {
		d.logf("%s model discovery repeated model ids %q; kept the first entry of each", id, repeated)
	}
	return result, nil
}

func (d *Daemon) invalidateHarnessModels(harness string) {
	d.harnessModelCatalogs.Range(func(key, value any) bool {
		if strings.HasPrefix(key.(string), harness+"\x00") {
			d.harnessModelCatalogs.Delete(key)
		}
		return true
	})
}

func (d *Daemon) harnessModels(ctx context.Context, harness string, kind harnessapi.Kind, refresh bool) (harnessModelCatalog, error) {
	catalog, _, err := d.loadHarnessModels(ctx, harness, kind, refresh)
	if err != nil {
		return harnessModelCatalog{}, err
	}
	overrides, err := modeltiers.ParseOverrides(d.setting(setting.ModelTierOverrides))
	if err != nil {
		return harnessModelCatalog{}, err
	}
	catalog.Models = append([]protocol.HarnessModel{}, catalog.Models...)
	catalog.TierDefaults = protocol.TierDefaults{}
	for i := range catalog.Models {
		model := &catalog.Models[i]
		assignment := modeltiers.Assign(overrides, modeltiers.Key{Harness: harness, Kind: kind, Model: model.ID}, protocol.Deref(model.Family))
		model.Tier, model.ShippedTier = nil, nil
		if assignment.Tier != "" {
			model.Tier = protocol.Ptr(protocol.ModelTier(assignment.Tier))
		}
		if assignment.Shipped != "" {
			model.ShippedTier = protocol.Ptr(protocol.ModelTier(assignment.Shipped))
		}
		model.TierSource = protocol.ModelTierSource(assignment.Source)
	}
	if model, ok := modeltiers.FirstOf(catalog.Models, modeltiers.Light); ok {
		catalog.TierDefaults.Light = protocol.Ptr(model.ID)
	}
	if model, ok := modeltiers.FirstOf(catalog.Models, modeltiers.Standard); ok {
		catalog.TierDefaults.Standard = protocol.Ptr(model.ID)
	}
	if model, ok := modeltiers.FirstOf(catalog.Models, modeltiers.Deep); ok {
		catalog.TierDefaults.Deep = protocol.Ptr(model.ID)
	}
	return catalog, nil
}

func (d *Daemon) resolveTierModel(ctx context.Context, harness string, tier modeltiers.Tier, explicit, fallback string) string {
	if explicit = strings.TrimSpace(explicit); explicit != "" {
		return explicit
	}
	catalog, err := d.harnessModels(ctx, harness, harnessapi.Terminal, false)
	if err != nil {
		d.logf("%s %s model discovery failed: %v; using fallback %q", harness, tier, err, fallback)
		return fallback
	}
	if model, ok := modeltiers.FirstOf(oneShotModels(catalog.Models), tier); ok {
		return model.ID
	}
	return fallback
}

func oneShotModels(models []protocol.HarnessModel) []protocol.HarnessModel {
	return slices.DeleteFunc(slices.Clone(models), func(m protocol.HarnessModel) bool {
		return m.OneShot == protocol.ModelCapabilitySupportUnsupported
	})
}

func (d *Daemon) oneShotModelRefused(ctx context.Context, agent, model string) error {
	if model == "" {
		return nil
	}
	m, listed, err := d.harnessModel(ctx, agent, harnessapi.Terminal, model, func(m protocol.HarnessModel) bool {
		return m.OneShot != protocol.ModelCapabilitySupportUnsupported && signedOut(m)
	})
	if err != nil || !listed {
		return nil
	}
	if m.OneShot == protocol.ModelCapabilitySupportUnsupported || m.Access == protocol.ModelCapabilitySupportUnsupported {
		return fmt.Errorf("%s cannot answer a background call; choose a model of another provider", model)
	}
	return nil
}

func (d *Daemon) harnessModel(ctx context.Context, agent string, kind harnessapi.Kind, id string, recheck func(protocol.HarnessModel) bool) (protocol.HarnessModel, bool, error) {
	return listedRechecked(func(refresh bool) (protocol.HarnessModel, bool, bool, error) {
		catalog, cached, err := d.loadHarnessModels(ctx, agent, kind, refresh)
		if err != nil {
			return protocol.HarnessModel{}, false, false, err
		}
		i := slices.IndexFunc(catalog.Models, func(m protocol.HarnessModel) bool { return m.ID == id })
		if i < 0 {
			return protocol.HarnessModel{}, false, cached, nil
		}
		return catalog.Models[i], true, cached, nil
	}, recheck)
}

func listedRechecked(read func(refresh bool) (model protocol.HarnessModel, listed, cached bool, err error), recheck func(protocol.HarnessModel) bool) (protocol.HarnessModel, bool, error) {
	model, listed, cached, err := read(false)
	if err != nil || !listed || !cached || !recheck(model) {
		return model, listed, err
	}
	model, listed, _, err = read(true)
	return model, listed, err
}

func signedOut(m protocol.HarnessModel) bool {
	return m.Access == protocol.ModelCapabilitySupportUnsupported
}

func (d *Daemon) handleHarnessModels(client *wsClient, msg *protocol.HarnessModelsMessage) {
	result := protocol.HarnessModelsResultMessage{Event: protocol.EventHarnessModelsResult, RequestID: msg.RequestID, Models: []protocol.HarnessModel{}}
	if strings.TrimSpace(msg.RequestID) == "" {
		result.Error = protocol.Ptr("missing request id")
		d.sendToClient(client, result)
		return
	}
	catalog, err := d.harnessModels(context.Background(), strings.TrimSpace(msg.Harness), msg.Kind, protocol.Deref(msg.Refresh))
	if err != nil {
		result.Error = protocol.Ptr(err.Error() + ". Refresh models after fixing the harness.")
	} else {
		result.Success = true
		result.Models = catalog.Models
		result.Detail = catalog.Detail
		result.TierDefaults = catalog.TierDefaults
	}
	d.sendToClient(client, result)
}
