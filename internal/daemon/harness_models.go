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
	Binary  string
}

type modelScope struct {
	profile string
	harness string
	kind    harnessapi.Kind
}

type modelCatalogKey struct {
	modelScope
	executable string
}

func (k modelCatalogKey) String() string {
	return strings.Join([]string{k.profile, k.harness, string(k.kind), k.executable}, "\x00")
}

func (d *Daemon) loadHarnessModels(ctx context.Context, scope modelScope, refresh bool) (catalog harnessModelCatalog, cached bool, err error) {
	if err := ctx.Err(); err != nil {
		return harnessModelCatalog{}, false, err
	}
	if err := delegationprefs.ValidateSelection(delegationprefs.Selection{Harness: scope.harness}, true); err != nil {
		return harnessModelCatalog{}, false, err
	}
	a := d.adapterOf(scope.harness, scope.kind)
	key := modelCatalogKey{modelScope: scope, executable: d.setting(executableSetting(scope.harness, scope.kind))}
	if refresh {
		d.invalidateHarnessModelsFor(scope.harness, scope.kind, scope.profile, false)
		d.harnessModelQueries.Forget(key.String())
	}
	health := a.Health(d.life.Context())
	binary := harnessapi.ExecutableStamp(health.Executable)
	if entry, ok := d.storedHarnessModels(key, binary); ok {
		return entry.Catalog, true, entry.Err
	}
	flight := d.harnessModelQueries.DoChan(key.String(), func() (any, error) {
		var entry harnessDiscovery
		if !d.life.Do("harness model discovery", func() {
			if stored, ok := d.storedHarnessModels(key, binary); ok {
				entry = stored
				return
			}
			entry.Catalog, entry.Err = d.queryHarnessModels(scope, a, refresh)
			if binary == "" {
				health = a.Health(d.life.Context())
				binary = harnessapi.ExecutableStamp(health.Executable)
			}
			entry.Binary = binary
			if health.Installation != harnessapi.Missing && health.Offered {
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

func (d *Daemon) storedHarnessModels(key modelCatalogKey, binary string) (harnessDiscovery, bool) {
	stored, ok := d.harnessModelCatalogs.Load(key)
	if !ok {
		return harnessDiscovery{}, false
	}
	entry := stored.(harnessDiscovery)
	updated := binary != "" && binary != entry.Binary
	return entry, !updated
}

func (d *Daemon) queryHarnessModels(scope modelScope, a harnessapi.Adapter, refresh bool) (harnessModelCatalog, error) {
	id := scope.harness
	ctx, cancel := context.WithTimeout(d.life.Context(), harnessModelDiscoveryTimeout)
	defer cancel()
	models, err := a.Models(ctx, scope.profile, refresh)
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
	d.invalidateHarnessModelsFor(harness, "", "", false)
}

func (d *Daemon) invalidateHarnessModelsFor(harness string, kind harnessapi.Kind, profile string, notify bool) {
	type changedKey struct {
		harness string
		kind    harnessapi.Kind
	}
	changed := map[changedKey]bool{}
	d.harnessModelCatalogs.Range(func(rawKey, _ any) bool {
		k := rawKey.(modelCatalogKey)
		if k.harness != harness {
			return true
		}
		if kind != "" && k.kind != kind {
			return true
		}
		if profile != "" && k.profile != profile && k.profile != "" {
			return true
		}
		d.harnessModelCatalogs.Delete(k)
		d.harnessModelQueries.Forget(k.String())
		changed[changedKey{harness: k.harness, kind: k.kind}] = true
		return true
	})
	if !notify || d.wsHub == nil {
		return
	}
	if kind != "" {
		changed[changedKey{harness: harness, kind: kind}] = true
	}
	for item := range changed {
		d.projectHarnessModelsChanged(item.harness, item.kind)
	}
}

func (d *Daemon) projectHarnessModelsChanged(harness string, kind harnessapi.Kind) {
	msg := protocol.HarnessModelsChangedMessage{
		Event:   protocol.EventHarnessModelsChanged,
		Harness: harness,
		Kind:    kind,
	}
	d.projectSnapshot(protocol.EventHarnessModelsChanged+":"+harness+":"+string(kind), func() {
		d.wsHub.PublishPerProfile(func(string) (any, bool) {
			return msg, true
		})
	})
}

func (d *Daemon) harnessModels(ctx context.Context, scope modelScope, refresh bool) (harnessModelCatalog, error) {
	catalog, _, err := d.loadHarnessModels(ctx, scope, refresh)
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
		assignment := modeltiers.Assign(overrides, modeltiers.Key{Harness: scope.harness, Kind: scope.kind, Model: model.ID}, protocol.Deref(model.Family))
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

func (d *Daemon) resolveTierModel(ctx context.Context, profile, harness string, tier modeltiers.Tier, explicit, fallback string) string {
	if explicit = strings.TrimSpace(explicit); explicit != "" {
		return explicit
	}
	catalog, err := d.harnessModels(ctx, modelScope{profile: profile, harness: harness, kind: harnessapi.Terminal}, false)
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

func (d *Daemon) oneShotModelRefused(ctx context.Context, profile, agent, model string) error {
	if model == "" {
		return nil
	}
	m, listed, err := d.harnessModel(ctx, modelScope{profile: profile, harness: agent, kind: harnessapi.Terminal}, model, func(m protocol.HarnessModel) bool {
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

func (d *Daemon) harnessModel(ctx context.Context, scope modelScope, id string, recheck func(protocol.HarnessModel) bool) (protocol.HarnessModel, bool, error) {
	return listedRechecked(func(refresh bool) (protocol.HarnessModel, bool, bool, error) {
		catalog, cached, err := d.loadHarnessModels(ctx, scope, refresh)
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
	scope := modelScope{harness: strings.TrimSpace(msg.Harness), kind: msg.Kind}
	if !protocol.Deref(msg.MachineModels) {
		scope.profile = client.selectedProfile()
	}
	catalog, err := d.harnessModels(context.Background(), scope, protocol.Deref(msg.Refresh))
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
