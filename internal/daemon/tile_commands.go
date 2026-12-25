package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"fmt"
	"maps"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/catalog"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

const (
	codeAmbiguousTile = "ambiguous_tile"
	codeNotABrowser   = "not_a_browser"
)

func (d *Daemon) tileCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"tile ls":    command.Typed(d.runTileLs),
		"tile show":  command.Typed(d.runTileShow),
		"tile call":  command.Typed(d.runTileCall),
		"tile wait":  command.Typed(d.runTileWait),
		"tile shot":  command.Typed(d.runTileShot),
		"tile press": command.Typed(d.runTilePress),
		"tile close": command.Typed(d.runTileClose),
	}
}

type placedTile struct {
	profileID string
	key       desktopTileKey
	desktop   string
	name      string
	kind      string
	params    string
	pane      profiles.Pane
	active    bool
}

func (key desktopTileKey) fullName() string { return key.desktopID + "/" + key.tileID }

func (tile placedTile) rules() tileKindRules {
	for _, rules := range paneKinds {
		if string(rules.kind) == tile.kind {
			return rules
		}
	}
	rules, _ := rulesOfTileKind(tile.kind)
	return rules
}

func (d *Daemon) tilesProfile(c command.Caller) (profiles.Profile, error) {
	if !d.on(setting.TileCallsEnabled) {
		return profiles.Profile{}, setting.TileCallsEnabled.Refusal()
	}
	return d.resolveGardenProfile(c.Session, c.Profile, "")
}

func (d *Daemon) placedTiles(profileID string) ([]placedTile, error) {
	_, desktops, err := d.profileStore(profileID).Arrangement()
	if err != nil {
		return nil, err
	}
	var tiles []placedTile
	holders := map[string]int{}
	for _, desktop := range desktops {
		place := func(id string) placedTile {
			holders[id]++
			return placedTile{
				profileID: profileID, key: desktopTileKey{desktopID: desktop.ID, tileID: id},
				desktop: profiles.DesktopLabel(desktop, desktops), name: id, active: desktop.ActivePaneID == id,
			}
		}
		for _, pane := range desktop.Panes {
			tile := place(pane.PaneID)
			tile.pane, tile.kind = pane, string(tileKindTerminal)
			if pane.Kind == profiles.PaneKindChat {
				tile.kind = string(tileKindChat)
			}
			tiles = append(tiles, tile)
		}
		for _, leaf := range layouttree.TileLeaves(desktop.Tree) {
			tile := place(leaf.TileID)
			tile.kind, tile.params = leaf.TileKind, leaf.TileParams
			tiles = append(tiles, tile)
		}
	}
	for i := range tiles {
		if holders[tiles[i].key.tileID] > 1 {
			tiles[i].name = tiles[i].key.fullName()
		}
	}
	return tiles, nil
}

func (d *Daemon) namedTile(profileID, name string) (placedTile, error) {
	tiles, err := d.placedTiles(profileID)
	if err != nil {
		return placedTile{}, err
	}
	var named []placedTile
	for _, tile := range tiles {
		if tile.key.fullName() == name {
			return tile, nil
		}
		if tile.key.tileID == name {
			named = append(named, tile)
		}
	}
	switch len(named) {
	case 0:
		return placedTile{}, refuseWithFix("Name a tile that {attn tile ls} lists.", command.CodeNotFound, "no tile %s in this profile", name)
	case 1:
		return named[0], nil
	}
	choices := make([]string, len(named))
	for i, tile := range named {
		choices[i] = fmt.Sprintf("%s (on %s)", tile.name, tile.desktop)
	}
	return placedTile{}, refuseWithFix("Pass one of these names.", codeAmbiguousTile, "%d tiles have the id %s: %s", len(named), name, strings.Join(choices, ", "))
}

func refuseWithFix(fix, code, format string, args ...any) *command.Refusal {
	refusal := command.Refuse(code, format, args...)
	refusal.Fix = fix
	return refusal
}

func (d *Daemon) callersTile(c command.Caller, name string) (placedTile, error) {
	profile, err := d.tilesProfile(c)
	if err != nil {
		return placedTile{}, err
	}
	return d.namedTile(profile.ID, name)
}

func (d *Daemon) tileListing(tile placedTile) protocol.TileListing {
	return protocol.TileListing{
		Tile: tile.name, Kind: tile.kind, Title: d.tileTitle(tile), Desktop: tile.desktop, DesktopID: tile.key.desktopID,
		Active: optionalTrue(tile.active),
	}
}

func (d *Daemon) runTileLs(_ context.Context, c command.Caller, _ command.TileLsArgs) (any, error) {
	profile, err := d.tilesProfile(c)
	if err != nil {
		return nil, err
	}
	tiles, err := d.placedTiles(profile.ID)
	if err != nil {
		return nil, err
	}
	result := protocol.TileListResult{Tiles: make([]protocol.TileListing, len(tiles))}
	for i, tile := range tiles {
		result.Tiles[i] = d.tileListing(tile)
	}
	return result, nil
}

func (d *Daemon) runTileShow(_ context.Context, c command.Caller, a command.TileShowArgs) (any, error) {
	tile, err := d.callersTile(c, a.Tile)
	if err != nil {
		return nil, err
	}
	opens, methods, err := d.tileMethods(c, tile)
	if err != nil {
		return nil, err
	}
	events, err := d.tileEvents(c, tile)
	if err != nil {
		return nil, err
	}
	shown := protocol.TileShowResult{Tile: d.tileListing(tile), Opens: opens, Methods: methods, Events: events}
	if a.Method != "" {
		called := builtInMethodName(tile, a.Method)
		at := slices.IndexFunc(methods, func(m protocol.TileMethod) bool { return m.Name == called })
		if at < 0 {
			return nil, noMethod(tile, a.Method, methods)
		}
		shown.Methods, shown.Events = methods[at:at+1], nil
		return shown, nil
	}
	for i := range methods {
		methods[i].Args, methods[i].Result = nil, nil
	}
	return shown, nil
}

func (d *Daemon) tileMethods(c command.Caller, tile placedTile) ([]string, []protocol.TileMethod, error) {
	methods := []protocol.TileMethod{}
	if tile.kind != string(layouttree.TileKindModule) {
		for _, tool := range d.builtInMethods(tile.rules().methods) {
			methods = append(methods, tool.method(tile.rules().methods))
		}
		return tile.rules().opens, methods, nil
	}
	source, screen, err := d.tileModule(c, tile)
	if err != nil {
		return nil, nil, err
	}
	for _, declared := range source.Manifest.Commands {
		if declared.Program != "" && slices.Contains(declared.Allow, callerKind(c)) {
			methods = append(methods, moduleMethod(declared))
		}
	}
	return screen.Opens, methods, nil
}

func builtInMethodName(tile placedTile, method string) string {
	if tile.kind == string(layouttree.TileKindModule) {
		return method
	}
	return strings.NewReplacer(" ", "_", "-", "_").Replace(method)
}

func (d *Daemon) tileModule(c command.Caller, tile placedTile) (modules.Source, modules.Screen, error) {
	var shown moduleTile
	if err := json.Unmarshal([]byte(tile.params), &shown); err != nil {
		return modules.Source{}, modules.Screen{}, err
	}
	if _, err := d.namedModule(c, shown.Module); err != nil {
		return modules.Source{}, modules.Screen{}, err
	}
	source, err := d.home.modules.Running(tile.profileID, shown.Module)
	if err != nil {
		return modules.Source{}, modules.Screen{}, refusedModule(err)
	}
	screen, err := d.moduleScreen(tile.profileID, shown.Module+"/"+shown.Screen)
	return source, screen, err
}

func moduleMethod(declared modules.Command) protocol.TileMethod {
	method := protocol.TileMethod{Name: declared.Name, Effect: protocol.ModuleEffect(declared.Effect)}
	if declared.Args != nil {
		method.Args, _ = declared.Args.Declared().(map[string]any)
	}
	if declared.Result != nil {
		method.Result = declared.Result.Declared()
	}
	return method
}

func (d *Daemon) builtInMethods(from tileMethodFamily) []agentTool {
	offered := d.offeredTools()
	var methods []agentTool
	for _, name := range offered.commandNames {
		tool := offered.tools[name]
		family, verb, _ := strings.Cut(tool.def.Command, " ")
		takesTile := from.filledArg == "" || tool.takes(from.filledArg)
		if family == from.family && verb != "" && takesTile && protocol.CommandRuns[tool.def.Command] == protocol.LocatorHome {
			methods = append(methods, tool)
		}
	}
	return methods
}

func (tool agentTool) takes(arg string) bool {
	_, required := tool.def.Args[arg]
	_, optional := tool.def.Args[arg+"?"]
	return required || optional
}

func (tool agentTool) methodName() string {
	family, _, _ := strings.Cut(tool.def.Name, "_")
	return strings.TrimPrefix(tool.def.Name, family+"_")
}

func (tool agentTool) filledByTile(from tileMethodFamily) []string {
	cmd, _ := toolCatalog().Command(tool.def.Command)
	at := slices.IndexFunc(cmd.Args, func(a catalog.Arg) bool { return a.Name == from.filledArg })
	if at < 0 {
		return nil
	}
	filled := []string{from.filledArg}
	for _, a := range cmd.Args {
		if a.Name != from.filledArg && a.OneOf != "" && a.OneOf == cmd.Args[at].OneOf {
			filled = append(filled, a.Name)
		}
	}
	return filled
}

func (tool agentTool) method(from tileMethodFamily) protocol.TileMethod {
	args := maps.Clone(tool.def.Args)
	for _, name := range tool.filledByTile(from) {
		delete(args, name)
		delete(args, name+"?")
	}
	return protocol.TileMethod{
		Name: tool.methodName(), Effect: protocol.ModuleEffect(tool.def.Effect), Summary: protocol.Ptr(tool.def.Title),
		Command: protocol.Ptr(tool.def.Command), Args: args, Result: tool.def.Result,
	}
}

func (d *Daemon) runTileCall(ctx context.Context, c command.Caller, a command.TileCallArgs) (any, error) {
	tile, err := d.callersTile(c, a.Tile)
	if err != nil {
		return nil, err
	}
	args, err := argumentObject(a.Args)
	if err != nil {
		return nil, err
	}
	if tile.kind == string(layouttree.TileKindModule) {
		return d.callModuleMethod(ctx, c, tile, a, args)
	}
	return d.callBuiltInMethod(ctx, c, tile, a, args)
}

func noMethod(tile placedTile, method string, methods []protocol.TileMethod) error {
	names := make([]string, len(methods))
	for i, m := range methods {
		names[i] = m.Name
	}
	return command.Refuse(command.CodeNoMethod, "%s is a %s tile with no method %s; its methods: %s", tile.name, tile.kind, method, cmp.Or(strings.Join(names, ", "), "none"))
}

func (d *Daemon) callModuleMethod(ctx context.Context, c command.Caller, tile placedTile, a command.TileCallArgs, args map[string]any) (any, error) {
	source, _, err := d.tileModule(c, tile)
	if err != nil {
		return nil, err
	}
	if declared, found := source.Manifest.CommandNamed(a.Method); !found || declared.Program == "" {
		_, methods, err := d.tileMethods(c, tile)
		if err != nil {
			return nil, err
		}
		return nil, noMethod(tile, a.Method, methods)
	}
	run, err := d.runModuleCommand(ctx, c, tile.profileID, moduleCall{
		module: source.Manifest.Name, command: a.Method, runID: a.Run, args: args,
		tile: &protocol.ModuleRunTile{DesktopID: tile.key.desktopID, TileID: tile.key.tileID},
	})
	if err != nil {
		return nil, err
	}
	switch run.Outcome {
	case protocol.ModuleCommandOutcomeOk:
		if run.Result == nil {
			return struct{}{}, nil
		}
		return run.Result, nil
	case protocol.ModuleCommandOutcomeRefused:
		return nil, command.Refuse(command.CodeRunRefused, "%s refused %s: %s (run %s)", run.Module, a.Method, protocol.Deref(run.Reason), run.RunID)
	}
	return nil, command.Refuse(command.CodeRunUnknown, "%s may or may not have run %s: %s (run %s)", run.Module, a.Method, protocol.Deref(run.Reason), run.RunID)
}

func (d *Daemon) callBuiltInMethod(ctx context.Context, c command.Caller, tile placedTile, a command.TileCallArgs, args map[string]any) (any, error) {
	from := tile.rules().methods
	methods := d.builtInMethods(from)
	called := builtInMethodName(tile, a.Method)
	at := slices.IndexFunc(methods, func(tool agentTool) bool { return tool.methodName() == called })
	if at < 0 {
		_, methods, err := d.tileMethods(c, tile)
		if err != nil {
			return nil, err
		}
		return nil, noMethod(tile, a.Method, methods)
	}
	tool := methods[at]
	if a.Run != "" {
		return nil, command.Usage("{run} names a run of a module's method, and %s runs attn's own command", called)
	}
	if err := refuseUnlessItReads(c, tool.def.Effect, "method "+called); err != nil {
		return nil, err
	}
	for _, name := range tool.filledByTile(from) {
		if _, given := args[name]; given {
			return nil, command.Usage("the tile fills %s in; leave it out", name)
		}
	}
	if from.filledArg != "" {
		subject, err := d.tileSubject(c, tile)
		if err != nil {
			return nil, err
		}
		args[from.filledArg] = subject
	}
	encoded, err := json.Marshal(args)
	if err != nil {
		return nil, err
	}
	if refusal := checkArguments(tool.def.Name, encoded, tool.input); refusal != nil {
		return nil, command.Refuse(modules.CodeBadValue, "%s", refusal.Message)
	}
	result, refusal := d.commandLayer().Run(ctx, c, tool.def.Command, encoded)
	if refusal != nil {
		return nil, refusal
	}
	return result, nil
}

func (d *Daemon) runTileShot(ctx context.Context, c command.Caller, a command.TileShotArgs) (any, error) {
	tile, err := d.callersTile(c, a.Tile)
	if err != nil {
		return nil, err
	}
	beside := strings.ReplaceAll(tile.name, "/", "-") + ".shot.png"
	to, _, err := d.callerPath(ctx, c, callerDestination("to", cmp.Or(a.To, beside)))
	if err != nil {
		return nil, err
	}
	picture, err := d.pictureOf(tile)
	if err != nil {
		return nil, err
	}
	width, height, err := d.saveShot(ctx, to, picture)
	if err != nil {
		return nil, err
	}
	return protocol.TileShotResult{File: to, Width: width, Height: height}, nil
}

func (d *Daemon) pictureOf(tile placedTile) (protocol.TileResultMessage, error) {
	if !tile.rules().browserPage {
		return d.askPlacedTiles(tile.profileID, tile.name, []placedTile{tile}, protocol.TileRequestMessage{Action: protocol.TileActionShot})
	}
	if d.browserHostFor(tile.profileID) == nil {
		return protocol.TileResultMessage{}, command.Refuse(command.CodeAppUnavailable, "the attn app is not open, so no page can be pictured")
	}
	page := browserTarget{
		desktopID: tile.key.desktopID, tileID: tile.key.tileID,
		location: agentLocation{profileID: tile.profileID, desktopID: tile.key.desktopID},
	}
	taken := d.runLocalBrowserControl(page, "screenshot", "", &browserControl{}, browserControlDefaultTimeout)
	if taken.err != "" {
		return protocol.TileResultMessage{}, command.Refuse(command.CodeRefused, "%s", taken.err)
	}
	return protocol.TileResultMessage{Png: &taken.data}, nil
}

func (d *Daemon) runTilePress(_ context.Context, c command.Caller, a command.TilePressArgs) (any, error) {
	tile, err := d.callersTile(c, a.Tile)
	if err != nil {
		return nil, err
	}
	request, err := tilePressRequest(tilePress{keys: a.Keys, hover: a.Hover, at: a.At, from: a.From, to: a.To})
	if err != nil {
		return nil, err
	}
	if why := tile.rules().refusesPress; why != "" {
		return nil, command.Refuse(command.CodeRefused, "%s", why)
	}
	reply, err := d.askPlacedTiles(tile.profileID, tile.name, []placedTile{tile}, request)
	if err != nil {
		return nil, err
	}
	return protocol.TilePressResult{Missed: reply.Missed}, nil
}

func (d *Daemon) runTileClose(ctx context.Context, c command.Caller, a command.TileCloseArgs) (any, error) {
	tile, err := d.callersTile(c, a.Tile)
	if err != nil {
		return nil, err
	}
	closed := protocol.TileCloseResult{Tile: tile.name, Closed: true}
	switch tile.kind {
	case string(tileKindChat):
		return nil, command.Refuse(command.CodeRefused, "%s is a chat, which ends with its agent; use {attn agent close}", tile.name)
	case string(tileKindTerminal):
		ended, err := d.runTerminalClose(ctx, c, command.TerminalCloseArgs{Terminal: string(tile.pane.RuntimeID), Desktop: tile.key.desktopID})
		if err != nil {
			return nil, err
		}
		then := ended.(command.Then)
		then.Result = closed
		return then, nil
	}
	if _, err := d.removeTile(d.profileStore(tile.profileID), tile.key); err != nil {
		return nil, err
	}
	d.publishArrangementChanged(tile.profileID)
	return closed, nil
}
