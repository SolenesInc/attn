package sessionmonitor

import (
	"maps"
	"reflect"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/stepclock"
)

type costOwner struct {
	Source    string
	Finalized bool
}

func (m *Monitor) loadCostLocked(state sessioncost.Checkpoint) {
	m.costInitialized, m.cost = state.Initialized, state.Sources
	m.updateCostTotalsLocked()
	m.costOwners = make(map[string]costOwner)
	for source, state := range m.cost {
		for id := range state.Observations {
			m.costOwners[id] = costOwner{Source: source}
		}
		for _, id := range state.Finalized {
			m.costOwners[id] = costOwner{Source: source, Finalized: true}
		}
	}
}

func (m *Monitor) costCheckpoint() sessioncost.Checkpoint {
	m.mu.Lock()
	defer m.mu.Unlock()
	return sessioncost.Checkpoint{Initialized: m.costInitialized, Sources: m.cost}
}

func (m *Monitor) initializeCostSources(cursors map[string]string, consumeLegacy bool) bool {
	m.mu.Lock()
	changed := !m.costInitialized
	sources := maps.Clone(m.cost)
	if sources == nil {
		sources = make(map[string]*sessioncost.Source)
	}
	for id, cursor := range cursors {
		if sources[id] != nil && sources[id].Initialized {
			continue
		}
		source := sources[id].Clone()
		source.Cursor, source.Initialized = cursor, true
		sources[id] = source
		changed = true
	}
	if consumeLegacy && sources[sessioncost.LegacySource] != nil && sources[sessioncost.LegacySource].Cursor != "" {
		source := sources[sessioncost.LegacySource].Clone()
		source.Cursor = ""
		sources[sessioncost.LegacySource] = source
		changed = true
	}
	if changed {
		m.costInitialized, m.cost = true, sources
		m.updateCostTotalsLocked()
	}
	m.mu.Unlock()
	return changed
}

func (m *Monitor) applyCostObservations(sourceID string, root bool, cursor string, observations []sessioncost.Observation) bool {
	m.mu.Lock()
	sources := maps.Clone(m.cost)
	if sources == nil {
		sources = make(map[string]*sessioncost.Source)
	}
	edited := make(map[string]*sessioncost.Source)
	edit := func(id string) *sessioncost.Source {
		if source := edited[id]; source != nil {
			return source
		}
		source := sources[id].Clone()
		sources[id], edited[id] = source, source
		return source
	}
	observed := edit(sourceID)
	changed := !m.costInitialized || !observed.Initialized || observed.Cursor != cursor || observed.Root != root
	observed.Cursor, observed.Initialized, observed.Root = cursor, true, root
	if m.costOwners == nil {
		m.costOwners = make(map[string]costOwner)
	}
	for _, observation := range observations {
		observation.ObservationID = strings.TrimSpace(observation.ObservationID)
		observation.Model = strings.TrimSpace(observation.Model)
		observation.Purpose = sessioncost.NewLedgerKey(observation.Model, observation.Purpose).Purpose
		if observation.ObservationID == "" || observation.Model == "" || !observation.Usage.HasUsage() {
			continue
		}
		if observation.Final {
			addObservedUsage(observed, observation)
			changed = true
			continue
		}
		owner, exists := m.costOwners[observation.ObservationID]
		if owner.Finalized {
			continue
		}
		if !exists {
			owner = costOwner{Source: sourceID}
			m.costOwners[observation.ObservationID] = owner
		}
		source := sources[owner.Source]
		prior, seen := source.Observations[observation.ObservationID]
		if seen && reflect.DeepEqual(prior, observation) {
			continue
		}
		source = edit(owner.Source)
		if seen {
			key := sessioncost.RequestLedgerKey(prior.Model, prior.Purpose, prior.Usage)
			key.FastMode = prior.FastMode
			source.Ledger[key] = source.Ledger[key].Subtract(prior.Usage)
		}
		addObservedUsage(source, observation)
		if source.Observations == nil {
			source.Observations = make(map[string]sessioncost.Observation)
		}
		source.Observations[observation.ObservationID] = observation
		changed = true
	}
	if changed {
		m.costInitialized, m.cost = true, sources
		m.updateCostTotalsLocked()
	}
	m.mu.Unlock()
	return changed
}

func addObservedUsage(source *sessioncost.Source, observation sessioncost.Observation) {
	if source.Ledger == nil {
		source.Ledger = make(sessioncost.Ledger)
	}
	key := sessioncost.RequestLedgerKey(observation.Model, observation.Purpose, observation.Usage)
	key.FastMode = observation.FastMode
	source.Ledger[key] = source.Ledger[key].Add(observation.Usage)
}

func (m *Monitor) markCostSource(sourceID string, incomplete, unavailable bool, cursor *string) bool {
	m.mu.Lock()
	source := m.cost[sourceID].Clone()
	source.MeasurementIncomplete = source.MeasurementIncomplete || incomplete
	source.UsageUnavailable = source.UsageUnavailable || unavailable
	if cursor != nil {
		source.Cursor, source.Initialized = *cursor, true
	}
	if unavailable {
		source.Initialized = true
	}
	if m.costInitialized && reflect.DeepEqual(m.cost[sourceID], source) {
		m.mu.Unlock()
		return false
	}
	sources := maps.Clone(m.cost)
	if sources == nil {
		sources = make(map[string]*sessioncost.Source)
	}
	sources[sourceID] = source
	m.costInitialized = m.costInitialized || unavailable || cursor != nil
	m.cost = sources
	m.updateCostTotalsLocked()
	m.mu.Unlock()
	return true
}

func (m *Monitor) publishCost() bool {
	m.mu.Lock()
	view := m.viewLocked()
	m.mu.Unlock()
	return m.publish(view)
}

func (m *Monitor) updateCostTotalsLocked() {
	m.costTotals = (sessioncost.Checkpoint{Sources: m.cost}).SourceTotals()
}

// CostFactWindow spaces one session's session.cost.changed facts. A working agent's usage grows about every 8 s (p50 on
// the production bus, 2026-11-01); replaying that bus's 24 h to 2026-11-29 through a 30 s window cut its cost facts
// from 19,976 to 7,320 and its busiest hour from 2,493 to 949.
const CostFactWindow = 30 * time.Second

const CostFactTimer stepclock.Name = "session-cost-fact"

func CostChange(previous, view View) (changed, durable, usageChanged bool) {
	if previous.CostInitialized.V != view.CostInitialized.V {
		changed, durable = true, true
	}
	if len(previous.Cost.Entries) != len(view.Cost.Entries) {
		changed, durable = true, true
	}
	for id, prior := range previous.Cost.Entries {
		if _, exists := view.Cost.Entries[id]; !exists {
			usageChanged = usageChanged || len(prior.Ledger) > 0 || prior.UsageUnavailable || prior.MeasurementIncomplete
		}
	}
	for id, source := range view.Cost.Entries {
		prior, exists := previous.Cost.Entries[id]
		flagsChanged := !exists || prior.Root != source.Root || prior.Initialized != source.Initialized || prior.UsageUnavailable != source.UsageUnavailable || prior.MeasurementIncomplete != source.MeasurementIncomplete
		ledgerChanged := !maps.Equal(prior.Ledger, source.Ledger)
		changed = changed || flagsChanged || ledgerChanged
		durable = durable || flagsChanged
		usageChanged = usageChanged || prior.UsageUnavailable != source.UsageUnavailable || prior.MeasurementIncomplete != source.MeasurementIncomplete || ledgerChanged
	}
	return
}

func (m *Monitor) StartCost() {
	if m == nil {
		return
	}
	if m.initializeCostSources(nil, false) {
		m.publishCost()
	}
}

func (m *Monitor) replaceCostSource(sourceID string, root bool, observations []sessioncost.Observation) bool {
	m.mu.Lock()
	var ledger sessioncost.Ledger
	for _, observation := range observations {
		observation.Model = strings.TrimSpace(observation.Model)
		observation.Purpose = sessioncost.NewLedgerKey(observation.Model, observation.Purpose).Purpose
		if observation.Model == "" || !observation.Usage.HasUsage() {
			continue
		}
		if ledger == nil {
			ledger = make(sessioncost.Ledger)
		}
		key := sessioncost.RequestLedgerKey(observation.Model, observation.Purpose, observation.Usage)
		key.FastMode = observation.FastMode
		ledger[key] = ledger[key].Add(observation.Usage)
	}
	next := &sessioncost.Source{
		Root:        root,
		Initialized: true,
		Ledger:      ledger,
	}
	prior := m.cost[sourceID]
	if m.costInitialized && prior != nil && prior.Root == next.Root && prior.Initialized == next.Initialized && !prior.UsageUnavailable && !prior.MeasurementIncomplete && len(prior.Observations) == 0 && len(prior.Finalized) == 0 && maps.Equal(prior.Ledger, next.Ledger) {
		m.mu.Unlock()
		return false
	}
	sources := maps.Clone(m.cost)
	if sources == nil {
		sources = make(map[string]*sessioncost.Source)
	}
	sources[sourceID] = next
	for id, owner := range m.costOwners {
		if owner.Source == sourceID {
			delete(m.costOwners, id)
		}
	}
	m.costInitialized, m.cost = true, sources
	m.updateCostTotalsLocked()
	m.mu.Unlock()
	return true
}

func (m *Monitor) ReportServerUsage(source string, root bool, observations []sessioncost.Observation) {
	if m != nil && m.replaceCostSource(source, root, observations) {
		m.publishCost()
	}
}
