package daemon

import (
	"encoding/json"
	"maps"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
)

const moduleChangedEvent = "module_changed"

var attnDataFacts = bus.Filter{
	"session.*",
	"profile.arrangement.changed",
	"pr.*",
	"repo.mute.changed",
	"author.mute.changed",
	"notification.*",
	"ask.*",
	"crew.*",
	FactOutpostChanged,
	FactSettingChanged,
	FactAutomationChanged,
	FactPhonesChanged,
	FactBotChanged,
	FactSeedWaitViewChanged,
}

type heldCard struct {
	source *homegateway.HomeGatewayCardSource
	gone   bool
	data   map[string]json.RawMessage
}

type phoneCards struct {
	*phoneWatches
	cardsMu  sync.Mutex
	subjects map[string][]any
	fresh    map[string]struct{}
	results  chan homegateway.HomeGatewayModuleResult

	held map[string]heldCard
}

func newPhoneCards() *phoneCards {
	return &phoneCards{phoneWatches: newPhoneWatches(), subjects: map[string][]any{}, fresh: map[string]struct{}{}, results: make(chan homegateway.HomeGatewayModuleResult), held: map[string]heldCard{}}
}

func cardWatches(conn *homeGatewayConn) *phoneWatches { return conn.cards.phoneWatches }

func (c *phoneCards) watch(module string, subjects []any) {
	c.cardsMu.Lock()
	defer c.cardsMu.Unlock()
	if len(c.subjects) == 0 {
		c.fresh[modules.ReservedName] = struct{}{}
		c.hold(modules.ReservedName)
	}
	if _, watched := c.subjects[module]; !watched {
		c.fresh[module] = struct{}{}
		c.hold(module)
		c.noteChanged(module)
	}
	c.subjects[module] = subjects
	c.noteChanged(modules.ReservedName)
}

func (c *phoneCards) unwatch(module string) {
	c.cardsMu.Lock()
	defer c.cardsMu.Unlock()
	delete(c.subjects, module)
	c.release(module)
	if len(c.subjects) == 0 {
		c.release(modules.ReservedName)
	}
}

func (c *phoneCards) watches(module string) bool {
	c.cardsMu.Lock()
	defer c.cardsMu.Unlock()
	_, watched := c.subjects[module]
	return watched
}

func (c *phoneCards) takeFresh(module string) bool {
	c.cardsMu.Lock()
	defer c.cardsMu.Unlock()
	_, fresh := c.fresh[module]
	delete(c.fresh, module)
	return fresh
}

func (c *phoneCards) subjectsShown() []any {
	c.cardsMu.Lock()
	defer c.cardsMu.Unlock()
	return slices.Concat(slices.Collect(maps.Values(c.subjects))...)
}

func (d *Daemon) homeGatewayCardWatch(conn *homeGatewayConn, message homegateway.HomeGatewayCardWatch) error {
	if message.Module != modules.ReservedName {
		conn.cards.watch(message.Module, message.Subjects)
	}
	return nil
}

func (d *Daemon) homeGatewayCardUnwatch(conn *homeGatewayConn, message homegateway.HomeGatewayCardUnwatch) error {
	conn.cards.unwatch(message.Module)
	return nil
}

func (d *Daemon) cardModuleChanged(module string) {
	d.home.homeGateway.noteChanged(cardWatches, module)
}

func (d *Daemon) everyCardModuleChanged() {
	d.home.homeGateway.mu.Lock()
	defer d.home.homeGateway.mu.Unlock()
	for conn := range d.home.homeGateway.conns {
		conn.cards.noteEveryChanged()
	}
}

func (d *Daemon) homeGatewaySendCardChanges(conn *homeGatewayConn) error {
	for _, module := range conn.cards.takeChanged() {
		if conn.cards.takeFresh(module) {
			delete(conn.cards.held, module)
		}
		held, holds := conn.cards.held[module]
		now := d.cardNow(conn, module)
		changed := homegateway.HomeGatewayModuleChanged{Event: moduleChangedEvent, Module: module, Reset: !holds, Gone: optionalTrue(now.gone), Changes: dataChanges(held.data, now.data)}
		if now.source != nil && (held.source == nil || !wireEqual(*held.source, *now.source)) {
			changed.Source = now.source
		}
		conn.cards.held[module] = now
		if holds && changed.Source == nil && len(changed.Changes) == 0 && held.gone == now.gone {
			continue
		}
		if err := homeGatewaySend(conn, changed); err != nil {
			return err
		}
	}
	return nil
}

func (d *Daemon) homeGatewaySendCardChangesThenResult(conn *homeGatewayConn, result homegateway.HomeGatewayModuleResult) error {
	if err := d.homeGatewaySendCardChanges(conn); err != nil {
		return err
	}
	return homeGatewaySend(conn, result)
}

func (d *Daemon) cardNow(conn *homeGatewayConn, module string) heldCard {
	profile := conn.phone.ProfileID
	if !d.on(setting.ModulesEnabled) {
		return heldCard{gone: true}
	}
	if module == modules.ReservedName {
		return heldCard{data: d.attnCardData(profile, conn.cards.subjectsShown())}
	}
	source, err := d.home.modules.Running(profile, module)
	if err != nil {
		return heldCard{gone: true}
	}
	return heldCard{source: cardSource(source), data: d.moduleCardData(profile, source.Manifest)}
}

func cardSource(source modules.Source) *homegateway.HomeGatewayCardSource {
	card := &homegateway.HomeGatewayCardSource{Version: source.Version, Files: homegateway.RecordString{}, Screens: []homegateway.HomeGatewayCardScreen{}}
	for name, content := range source.Files.Wire() {
		card.Files[name] = content
	}
	for _, screen := range source.Manifest.Screens {
		if screen.Place == modules.PlaceChat {
			card.Screens = append(card.Screens, homegateway.HomeGatewayCardScreen{Name: screen.Name, Script: optionalText(screen.Script), Surface: optionalText(screen.Surface)})
		}
	}
	for _, data := range source.Manifest.Data {
		if data.In != modules.DataAtHome {
			card.LocalData = append(card.LocalData, homegateway.HomeGatewayModuleLocalData{Name: data.Name, In: homegateway.HomeGatewayModuleDataIn(data.In)})
		}
	}
	return card
}

func (d *Daemon) moduleCardData(profile string, manifest modules.Manifest) map[string]json.RawMessage {
	out := map[string]json.RawMessage{}
	put := d.cardDataPut(out)
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	tree, err := d.moduleTreeLocked(profile, manifest)
	if err != nil {
		d.logf("Home Gateway: data of module %s: %v", manifest.Name, err)
		return out
	}
	for name, value := range tree {
		items, isMap := value.(map[string]any)
		if !isMap || len(items) == 0 {
			put(value, manifest.Name, name)
			continue
		}
		for key, item := range items {
			put(item, manifest.Name, name, key)
		}
	}
	return out
}

func (d *Daemon) cardDataPut(out map[string]json.RawMessage) func(value any, path ...string) {
	return func(value any, path ...string) {
		raw, err := json.Marshal(value)
		if err != nil {
			d.logf("Home Gateway: encoding %s: %v", modules.FormatPath(path), err)
			return
		}
		out[strings.Join(path, "\x00")] = raw
	}
}

func dataChanges(held, now map[string]json.RawMessage) []homegateway.HomeGatewayDataChange {
	changes := []homegateway.HomeGatewayDataChange{}
	for _, path := range slices.Sorted(maps.Keys(held)) {
		if _, kept := now[path]; !kept {
			changes = append(changes, homegateway.HomeGatewayDataChange{Path: strings.Split(path, "\x00")})
		}
	}
	for _, path := range slices.Sorted(maps.Keys(now)) {
		if string(held[path]) != string(now[path]) {
			changes = append(changes, homegateway.HomeGatewayDataChange{Path: strings.Split(path, "\x00"), Value: now[path]})
		}
	}
	return changes
}

func (d *Daemon) homeGatewayModuleWrite(conn *homeGatewayConn, message homegateway.HomeGatewayModuleWrite) error {
	person := command.Caller{Profile: conn.phone.ProfileID}
	value, err := sentValue(message.Value)
	if err == nil {
		_, err = d.writeModuleData(person, message.Module, message.Path, value)
	}
	d.life.Go("homeGatewayModuleWrite", func() { conn.answerCard(message.RequestID, ended(err)) })
	return nil
}

func sentValue(value any) (any, error) {
	if value == nil {
		return nil, nil
	}
	raw, err := json.Marshal(value)
	if err != nil {
		return nil, err
	}
	return modules.DecodeValue(raw)
}

func (d *Daemon) homeGatewayModuleRunLater(conn *homeGatewayConn, message homegateway.HomeGatewayModuleRun) error {
	d.life.Go("homeGatewayModuleRun", func() {
		if strings.Contains(message.Command, ".") {
			conn.answerCard(message.RequestID, d.runCardCommand(conn, message))
			return
		}
		conn.answerCard(message.RequestID, d.runOwnCommand(conn, message))
	})
	return nil
}

func (d *Daemon) runOwnCommand(conn *homeGatewayConn, message homegateway.HomeGatewayModuleRun) homegateway.HomeGatewayModuleResult {
	person := command.Caller{Profile: conn.phone.ProfileID}
	profile, err := d.modulesProfile(person)
	if err != nil {
		return ended(err)
	}
	raw, err := json.Marshal(message.Args)
	if err != nil {
		return ended(err)
	}
	args, err := argumentObject(raw)
	if err != nil {
		return ended(err)
	}
	ran, err := d.runModuleCommand(d.life.Context(), person, profile, moduleCall{
		module: message.Module, command: message.Command, runID: message.RunID, args: args, unprompted: protocol.Deref(message.Unprompted),
	})
	if err != nil {
		return ended(err)
	}
	return homegateway.HomeGatewayModuleResult{Outcome: protocol.Ptr(homegateway.HomeGatewayActionOutcome(ran.Outcome)), Reason: ran.Reason, Result: ran.Result}
}

func ended(err error) homegateway.HomeGatewayModuleResult {
	if err != nil {
		return homegateway.HomeGatewayModuleResult{Outcome: protocol.Ptr(homegateway.HomeGatewayActionOutcomeRefused), Reason: protocol.Ptr(err.Error())}
	}
	return homegateway.HomeGatewayModuleResult{Outcome: protocol.Ptr(homegateway.HomeGatewayActionOutcomeOk)}
}

func (c *homeGatewayConn) answerCard(requestID string, result homegateway.HomeGatewayModuleResult) {
	result.Event, result.RequestID = "module_result", requestID
	select {
	case c.cards.results <- result:
	case <-c.ctx.Done():
	}
}

func moduleResultUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayModuleResult{Event: "module_result", RequestID: to.RequestID, Outcome: protocol.Ptr(homegateway.HomeGatewayActionOutcomeRefused), Reason: &why}
}
