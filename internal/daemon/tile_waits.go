package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

const (
	codeNoEvent    = "no_event"
	codeTileClosed = "tile_closed"
)

const tileWaitDefault = 40 * time.Second // A script's call ends after 50 s (scriptCallLimit); tile_ls and 2 tile_show beside a wait took 16 ms at most (20 calls, 2026-12-22).

const TileWaitTimer stepclock.Name = "tile-wait"

type tileWait struct {
	profileID string
	tile      desktopTileKey
	module    string
	event     string
	heard     chan any
	recheck   chan struct{}
}

type tileWaits struct {
	mu          sync.Mutex
	open        []*tileWait
	unsubscribe func()
}

func (waits *tileWaits) add(wait *tileWait) (remove func()) {
	waits.mu.Lock()
	defer waits.mu.Unlock()
	waits.open = append(waits.open, wait)
	return func() {
		waits.mu.Lock()
		defer waits.mu.Unlock()
		waits.open = slices.DeleteFunc(waits.open, func(open *tileWait) bool { return open == wait })
	}
}

func (waits *tileWaits) each(do func(*tileWait)) {
	waits.mu.Lock()
	defer waits.mu.Unlock()
	for _, wait := range waits.open {
		do(wait)
	}
}

func (d *Daemon) subscribeTileWaitFacts() {
	d.home.tileWaits.unsubscribe = d.eventBus.Subscribe(
		bus.Filter{FactProfileArrangementChanged, FactProfileDeleted, FactSettingChanged},
		func(bus.Event) { d.recheckTileWaits() },
	)
}

func (d *Daemon) unsubscribeTileWaitFacts() {
	if d.home.tileWaits.unsubscribe != nil {
		d.home.tileWaits.unsubscribe()
		d.home.tileWaits.unsubscribe = nil
	}
}

func (d *Daemon) recheckTileWaits() {
	d.home.tileWaits.each(func(wait *tileWait) {
		select {
		case wait.recheck <- struct{}{}:
		default:
		}
	})
}

func (d *Daemon) programEvent(p *programProcess, name string, value json.RawMessage, tile string) {
	d.programWrites(p, func(manifest modules.Manifest) {
		declared, ok := manifest.EventNamed(name)
		if !ok {
			p.complain("event %s, which module.toml does not declare; declare it as [event.%s]", name, name)
			return
		}
		if err := declared.CheckValue(value); err != nil {
			p.complain("event %s: %v", name, err)
			return
		}
		var said any = struct{}{}
		if value != nil {
			said = value
		}
		d.home.tileWaits.each(func(wait *tileWait) {
			if wait.profileID != p.key.profile || wait.module != p.key.module || wait.event != name || tile != "" && tile != wait.tile.fullName() {
				return
			}
			select {
			case wait.heard <- said:
			default:
			}
		})
	})
}

func (d *Daemon) tileEvents(c command.Caller, tile placedTile) ([]protocol.TileEvent, error) {
	if tile.kind != string(layouttree.TileKindModule) {
		return nil, nil
	}
	source, _, err := d.tileModule(c, tile)
	if err != nil {
		return nil, err
	}
	var events []protocol.TileEvent
	for _, declared := range source.Manifest.Events {
		event := protocol.TileEvent{Name: declared.Name}
		if declared.Value != nil {
			event.Value = declared.Value.Declared()
		}
		events = append(events, event)
	}
	return events, nil
}

func (d *Daemon) runTileWait(ctx context.Context, c command.Caller, a command.TileWaitArgs) (any, error) {
	limit := tileWaitDefault
	if a.Timeout != nil {
		if *a.Timeout < 1 {
			return nil, command.Usage("{timeout} must be positive; got %d", *a.Timeout)
		}
		limit = time.Duration(*a.Timeout) * time.Second
	}
	tile, err := d.callersTile(c, a.Tile)
	if err != nil {
		return nil, err
	}
	if tile.kind != string(layouttree.TileKindModule) {
		return nil, noEvent(tile, a.Event, nil)
	}
	source, _, err := d.tileModule(c, tile)
	if err != nil {
		return nil, err
	}
	wait := &tileWait{
		profileID: tile.profileID, tile: tile.key, module: source.Manifest.Name, event: a.Event,
		heard: make(chan any, 1), recheck: make(chan struct{}, 1),
	}
	defer d.home.tileWaits.add(wait)()
	expired := make(chan struct{})
	timer := d.clock.AfterFunc(TileWaitTimer, limit, func() { close(expired) })
	defer timer.Stop()
	for {
		if err := d.mayStillHear(c, tile, wait); err != nil {
			return wait.heardOr(err)
		}
		select {
		case value := <-wait.heard:
			return value, nil
		case <-wait.recheck:
		case <-expired:
			return wait.heardOr(command.Refuse(command.CodeTimeout, "no event %s from %s in %s", a.Event, tile.name, limit))
		case <-ctx.Done():
			if d.stopping() {
				return nil, errDaemonStopping
			}
			return nil, ctx.Err()
		}
	}
}

func (wait *tileWait) heardOr(err error) (any, error) {
	select {
	case value := <-wait.heard:
		return value, nil
	default:
		return nil, err
	}
}

func (d *Daemon) mayStillHear(c command.Caller, waitedOn placedTile, wait *tileWait) error {
	if _, err := d.tilesProfile(c); err != nil {
		return err
	}
	if err := d.requireActiveHomeModule(); err != nil {
		return err
	}
	tiles, err := d.placedTiles(wait.profileID)
	if err != nil {
		return err
	}
	at := slices.IndexFunc(tiles, func(tile placedTile) bool { return tile.key == wait.tile })
	if at < 0 {
		return command.Refuse(codeTileClosed, "%s was closed or moved to another desktop; if it moved, {attn tile ls} lists it under its new name", waitedOn.name)
	}
	source, _, err := d.tileModule(c, tiles[at])
	if err != nil {
		return err
	}
	if _, declared := source.Manifest.EventNamed(wait.event); !declared || source.Manifest.Name != wait.module {
		return noEvent(tiles[at], wait.event, source.Manifest.Events)
	}
	programs := d.moduleProgramsEvent(wait.profileID, source).Programs
	started := func(program protocol.ModuleScreenProgram) bool {
		return program.State == protocol.ModuleProgramStatusStarted
	}
	if !slices.ContainsFunc(programs, started) {
		return command.Refuse(modules.CodeNotRunning, "no program of %s is started, so %s says nothing", wait.module, waitedOn.name)
	}
	return nil
}

func noEvent(tile placedTile, event string, declared []modules.Event) error {
	names := make([]string, len(declared))
	for i, e := range declared {
		names[i] = e.Name
	}
	return command.Refuse(codeNoEvent, "%s is a %s tile with no event %s; its events: %s", tile.name, tile.kind, event, cmp.Or(strings.Join(names, ", "), "none"))
}
