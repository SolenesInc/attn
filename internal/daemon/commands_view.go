package daemon

import (
	"context"
	"errors"
	"fmt"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/viewlang"
	"github.com/victorarias/attn/internal/views"
)

func (d *Daemon) keptViewCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"view guide":   command.Typed(d.runViewGuide),
		"view list":    command.Typed(d.runViewList),
		"view read":    command.Typed(d.runViewRead),
		"view export":  command.Typed(d.runViewExport),
		"view keep":    command.Typed(d.runViewKeep),
		"view edit":    command.Typed(d.runViewEdit),
		"view restore": command.Typed(d.runViewRestore),
		"view fork":    command.Typed(d.runViewFork),
		"view rename":  command.Typed(d.runViewRename),
		"view follow":  command.Typed(d.runViewFollow),
		"view reload":  command.Typed(d.runViewReload),
		"view delete":  command.Typed(d.runViewDelete),
		"view show":    command.Typed(d.runViewShow),
		"view hide":    command.Typed(d.runViewHide),
		"view shot":    command.Typed(d.runViewShot),
		"view press":   command.Typed(d.runViewPress),
	}
}

// viewsProfile is the profile whose views the caller works with, while
// views_enabled is on.
func (d *Daemon) viewsProfile(c command.Caller) (profiles.Profile, error) {
	if !d.on(setting.ViewsEnabled) {
		return profiles.Profile{}, errViewsOff
	}
	return d.resolveGardenProfile(c.Session, c.Profile, "")
}

var errViewsOff = errors.New("views are off: turn on the experimental setting views_enabled")

func (d *Daemon) runViewGuide(_ context.Context, _ command.Caller, a command.ViewGuideArgs) (any, error) {
	if !d.on(setting.ViewsEnabled) {
		return nil, errViewsOff
	}
	reference, err := viewlang.Reference()
	if err != nil {
		return nil, err
	}
	if a.Part == "" {
		return command.Teaching(reference.Guide), nil
	}
	page, ok := reference.Part(a.Part)
	if !ok {
		return nil, command.Refuse(command.CodeNotFound, "the view language has no part %s", a.Part)
	}
	return command.Teaching(page), nil
}

// refusedView turns a refusal of the views rules into the command's refusal,
// each problem on its own line.
func refusedView(err error) error {
	var refused *views.Refusal
	if !errors.As(err, &refused) {
		return err
	}
	message := refused.Message
	for _, problem := range refused.Problems {
		message += fmt.Sprintf("\nline %d: %s %s", problem.Line, problem.Text, problem.Fix)
	}
	return command.Refuse(refused.Code, "%s", message)
}

func notKept(name string) error {
	return command.Refuse(command.CodeNotFound, "this profile keeps no view %s", name)
}

// namedView is a view of the profile by its name: a kept view, or one of
// attn's own with the override its edits keep, if any.
type namedView struct {
	name    string
	builtIn bool
	plugin  string
	kept    *store.KeptView
}

// version is the view's newest version. One of attn's own that was never
// edited reads as version 1, which its first edit saves it as.
func (v namedView) version() int {
	if v.kept == nil {
		return 1
	}
	return v.kept.Version
}

// shipped is whether the view is one of attn's own that was never edited.
func (v namedView) shipped() bool { return v.kept == nil }

// machine is the machine a new version of the kept view, made of files and
// saved from saver, runs on. The home holds attn's own views.
func (v namedView) machine(files views.Files, saver string) string {
	if v.builtIn {
		return ""
	}
	runsOn := ""
	if v.kept != nil {
		runsOn = v.kept.MachineID
	}
	return viewMachine(files, runsOn, saver)
}

// saved places the view's newest version once a save made it.
func (d *Daemon) saved(ctx context.Context, profileID string, view namedView) {
	if view.kept == nil {
		d.placed(ctx, profileID, view.name)
		return
	}
	d.replaced(ctx, *view.kept)
}

func (d *Daemon) namedView(profileID, name string) (namedView, error) {
	pluginName, _ := d.pluginViewOwner(name)
	view := namedView{name: name, builtIn: views.BuiltIn(name), plugin: pluginName}
	kept, found, err := d.store.KeptView(profileID, name)
	switch {
	case err != nil:
		return view, err
	case found:
		view.kept = &kept
	case !view.builtIn && view.plugin == "":
		return view, notKept(name)
	}
	return view, nil
}

func (d *Daemon) files(profileID string, view namedView) (views.Files, error) {
	if view.shipped() {
		if view.builtIn {
			files, _ := views.Shipped(view.name)
			return files, nil
		}
		return d.pluginViewFiles(view.name)
	}
	return d.store.ViewFiles(profileID, view.name, view.kept.Version)
}

// callerViewFolder reads the folder at the caller's path on the caller's
// machine, and the id of that machine.
func (d *Daemon) callerViewFolder(ctx context.Context, c command.Caller, arg, value string) (views.Files, []string, string, error) {
	path, found, err := d.callerPath(ctx, c, callerFile(arg, value))
	if err != nil {
		return nil, nil, "", err
	}
	host := callerHost(ctx)
	read := protocol.ViewFolderReadMessage{Cmd: protocol.CmdViewFolderRead, Path: path}
	if host != "" {
		read.Host = protocol.Ptr(host)
	}
	folder, err := Call[protocol.ViewFolder](ctx, d.router(), read)
	if err != nil {
		_, err = found.explain(nil, d.tileDocumentError(host, err))
		return nil, nil, "", err
	}
	if folder.Bytes > views.MaxBytes {
		return nil, nil, "", command.Refuse(command.CodeTooLarge, "the view's files hold %d bytes, more than the %d a view keeps", folder.Bytes, views.MaxBytes)
	}
	files, err := decodedViewFiles(stringsOf(folder.Files))
	return files, folder.Missing, d.machineFor(host).ID(), err
}

func callerHost(ctx context.Context) string {
	if origin, remote := OriginOf(ctx); remote {
		return origin.Host
	}
	return ""
}

// viewMachine is the machine a version of a view made of files runs on: none,
// so the home holds it, when it runs no command; else the machine its
// commands already run on, or the machine of whoever saves the first version
// with commands.
func viewMachine(files views.Files, runsOn, saver string) string {
	if len(viewCommands(viewlang.Check(string(files[views.ViewFile]), viewlang.Folder{}).Parts)) == 0 {
		return ""
	}
	if runsOn != "" {
		return runsOn
	}
	return saver
}

func savedVersion(c command.Caller, note string) store.ViewVersion {
	return store.ViewVersion{Note: strings.TrimSpace(note), SavedAt: time.Now(), SavedBy: string(c.Session)}
}

// replaced places the view's newest version, and takes the folder off the
// machine that held view before, when placement succeeded on another machine.
func (d *Daemon) replaced(ctx context.Context, view store.KeptView) {
	if err := d.placeKeptView(ctx, view.ProfileID, view.Name); err != nil {
		d.logf("kept view %s: %v", view.Name, err)
		return
	}
	if now, kept, err := d.store.KeptView(view.ProfileID, view.Name); err == nil && kept &&
		now.Folder != "" && now.FolderVersion == now.Version &&
		d.machineFor(now.MachineID).ID() != d.machineFor(view.MachineID).ID() {
		d.removeKeptViewFolder(ctx, view)
	}
}

func (d *Daemon) removeKeptViewFolder(ctx context.Context, view store.KeptView) {
	remove := protocol.ViewFolderWriteMessage{Cmd: protocol.CmdViewFolderWrite, ProfileID: view.ProfileID, View: view.Name, Files: protocol.RecordString{}}
	if host := d.machineFor(view.MachineID).Outpost(); host != "" {
		remove.Host = protocol.Ptr(host)
	}
	if _, err := Call[protocol.ViewFolderWritten](ctx, d.router(), remove); err != nil {
		d.logf("remove the folder of view %s from its machine: %v", view.Name, err)
	}
}

func (d *Daemon) placed(ctx context.Context, profileID, name string) {
	if err := d.placeKeptView(ctx, profileID, name); err != nil {
		d.logf("kept view %s: %v", name, err)
	}
}

func (d *Daemon) runViewKeep(ctx context.Context, c command.Caller, a command.ViewKeepArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	if err := views.CheckName(a.Name); err != nil {
		return nil, refusedView(err)
	}
	follows := ""
	if a.Follow {
		if follows, err = d.followedFolder(ctx, c, a.Path); err != nil {
			return nil, err
		}
	}
	folder, _, machineID, err := d.callerViewFolder(ctx, c, "path", a.Path)
	if err != nil {
		return nil, err
	}
	keep := views.Kept
	if a.Follow {
		keep = views.Followed
	}
	files, err := keep(folder, d.on(setting.ScriptedTilesEnabled))
	if err != nil {
		return nil, refusedView(err)
	}
	if err := d.store.KeepView(profile.ID, a.Name, viewMachine(files, "", machineID), savedVersion(c, a.Note), files); errors.Is(err, store.ErrViewExists) {
		return nil, command.Refuse(command.CodeExists, "this profile already keeps a view %s", a.Name)
	} else if err != nil {
		return nil, err
	}
	if follows != "" {
		if err := d.store.SetViewFollows(profile.ID, a.Name, follows); err != nil {
			return nil, err
		}
		d.watchFollowedFolder(follows)
	}
	d.evictViewStoreSchema(profile.ID, a.Name)
	d.noteViewsChanged()
	d.dataSets.dirtyView(profile.ID, a.Name)
	d.placed(ctx, profile.ID, a.Name)
	return protocol.ViewKeepResult{View: a.Name, Version: 1}, nil
}

func (d *Daemon) runViewEdit(ctx context.Context, c command.Caller, a command.ViewEditArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	view, err := d.namedView(profile.ID, a.View)
	if err != nil {
		return nil, err
	}
	if view.kept != nil && view.kept.Follows != "" {
		return nil, command.Refuse(command.CodeFollows, "%s follows %s, whose files it saves whenever they change", view.name, view.kept.Follows)
	}
	folder, missing, saver, err := d.callerViewFolder(ctx, c, "from", a.From)
	if err != nil {
		return nil, err
	}
	kept, err := d.files(profile.ID, view)
	if err != nil {
		return nil, err
	}
	files, err := views.Edited(view.name, view.version(), kept, folder, missing, d.on(setting.ScriptedTilesEnabled))
	if err != nil {
		return nil, refusedView(err)
	}
	var version int
	if view.shipped() {
		note := "as attn shipped it"
		machineID := ""
		if view.plugin != "" {
			note = fmt.Sprintf("as plugin %s shipped it", view.plugin)
			machineID = viewMachine(files, "", saver)
		}
		shipped := savedVersion(c, note)
		shipped.SavedBy = ""
		version, err = 2, d.store.OverrideView(profile.ID, view.name, machineID, view.plugin, shipped, kept, savedVersion(c, a.Note), files)
	} else {
		version, err = d.store.SaveViewVersion(profile.ID, view.name, view.version(), view.machine(files, saver), savedVersion(c, a.Note), files)
	}
	if errors.Is(err, store.ErrStaleView) || errors.Is(err, store.ErrViewExists) {
		return nil, command.Refuse(command.CodeStaleExport, "%s changed while saving; export it again into another folder and reapply your change", view.name)
	} else if err != nil {
		return nil, err
	}
	d.noteViewsChanged()
	d.dataSets.dirtyView(profile.ID, view.name)
	d.saved(ctx, profile.ID, view)
	return protocol.ViewEditResult{View: view.name, Version: version, PreviousVersion: view.version()}, nil
}

func (d *Daemon) runViewRestore(ctx context.Context, c command.Caller, a command.ViewRestoreArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	view, err := d.namedView(profile.ID, a.View)
	if err != nil {
		return nil, err
	}
	if a.Original {
		return d.restoreOriginal(profile.ID, view, a.Version)
	}
	if view.kept != nil && view.kept.Follows != "" {
		return nil, command.Refuse(command.CodeFollows, "%s follows %s, whose files it saves whenever they change", view.name, view.kept.Follows)
	}
	if view.shipped() {
		if view.plugin != "" {
			return nil, command.Refuse(command.CodeNotFound, "%s shows what plugin %s ships and has no earlier version", view.name, view.plugin)
		}
		return nil, command.Refuse(command.CodeNotFound, "%s shows what attn ships and has no earlier version", view.name)
	}
	restore := view.version() - 1
	if a.Version != nil {
		restore = int(*a.Version)
	}
	versions, err := d.store.ViewVersions(profile.ID, view.name)
	if err != nil {
		return nil, err
	}
	if !slices.ContainsFunc(versions, func(v store.ViewVersion) bool { return v.Version == restore }) || restore == view.version() {
		return nil, command.Refuse(command.CodeNotFound, "%s has no earlier version %d; its versions are 1 to %d", view.name, restore, view.version())
	}
	files, err := d.store.ViewFiles(profile.ID, view.name, restore)
	if err != nil {
		return nil, err
	}
	saved := savedVersion(c, "")
	saved.RestoredFrom = restore
	version, err := d.store.SaveViewVersion(profile.ID, view.name, view.version(), view.machine(files, d.machineFor(callerHost(ctx)).ID()), saved, files)
	if errors.Is(err, store.ErrStaleView) {
		return nil, command.Refuse(command.CodeStaleExport, "%s changed while restoring", view.name)
	} else if err != nil {
		return nil, err
	}
	d.noteViewsChanged()
	d.dataSets.dirtyView(profile.ID, view.name)
	d.saved(ctx, profile.ID, view)
	return protocol.ViewRestoreResult{View: view.name, Version: protocol.Ptr(version), RestoredFrom: protocol.Ptr(restore)}, nil
}

// restoreOriginal drops the override of a view attn or a plugin ships, so the
// view shows what is shipped again and follows its changes.
func (d *Daemon) restoreOriginal(profileID string, view namedView, version *int64) (any, error) {
	if !view.builtIn && view.plugin == "" {
		return nil, command.Refuse(command.CodeNotBuiltIn, "%s is not one of attn's own views, so it has no original; restore one of its versions", view.name)
	}
	if !view.builtIn && !view.shipped() && view.kept.OverridesPlugin != view.plugin {
		return nil, command.Refuse(command.CodeNotBuiltIn, "%s is a view this profile keeps, not an edit of plugin %s's view, so it has no original; restore one of its versions", view.name, view.plugin)
	}
	if version != nil {
		return nil, command.Refuse(command.CodeUsage, "pass a version or original, not both")
	}
	if !view.shipped() {
		if err := d.discardKeptViewFiles(*view.kept); err != nil {
			return nil, err
		}
		if _, err := d.deleteViewStores(*view.kept); err != nil {
			return nil, err
		}
		if err := d.store.DeleteView(*view.kept, d.machineFor(view.kept.MachineID).ID()); err != nil {
			return nil, err
		}
		d.evictViewStoreSchema(profileID, view.name)
		d.noteViewsChanged()
		d.dataSets.dirtyView(profileID, view.name)
		if view.builtIn {
			if err := d.shipBuiltInView(profileID, view.name); err != nil {
				return nil, err
			}
		} else {
			if err := d.shipPluginView(profileID, view.name); err != nil {
				return nil, err
			}
		}
		if folder, err := keptViewFolder(profileID, view.name); err == nil {
			doc := tileDocument{path: filepath.Join(folder, views.ViewFile)}
			d.tileDocuments.bump([]string{doc.path})
			d.desktopTiles.mu.Lock()
			if held := d.desktopTiles.documents[doc]; held != nil {
				held.kept = keptViewKey{}
			}
			d.desktopTiles.signalHostLocked(doc.host)
			d.desktopTiles.mu.Unlock()
			d.viewAnswersChanged(profileID, doc)
		}
	}
	result := protocol.ViewRestoreResult{View: view.name, Original: protocol.Ptr(true)}
	if view.plugin != "" {
		result.Plugin = protocol.Ptr(view.plugin)
	}
	return result, nil
}

func (d *Daemon) runViewFork(ctx context.Context, c command.Caller, a command.ViewForkArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	view, err := d.namedView(profile.ID, a.View)
	if err != nil {
		return nil, err
	}
	if err := views.CheckName(a.Name); err != nil {
		return nil, refusedView(err)
	}
	files, err := d.files(profile.ID, view)
	if err != nil {
		return nil, err
	}
	machineID := ""
	if view.kept != nil {
		machineID = view.kept.MachineID
	}
	saved := savedVersion(c, fmt.Sprintf("a copy of version %d of %s", view.version(), view.name))
	if err := d.store.KeepView(profile.ID, a.Name, machineID, saved, files); errors.Is(err, store.ErrViewExists) {
		return nil, command.Refuse(command.CodeExists, "this profile already keeps a view %s", a.Name)
	} else if err != nil {
		return nil, err
	}
	d.evictViewStoreSchema(profile.ID, a.Name)
	d.noteViewsChanged()
	d.dataSets.dirtyView(profile.ID, a.Name)
	d.placed(ctx, profile.ID, a.Name)
	return protocol.ViewForkResult{View: a.Name, From: view.name, Version: 1}, nil
}

func (d *Daemon) runViewDelete(ctx context.Context, c command.Caller, a command.ViewDeleteArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	if views.BuiltIn(a.View) {
		return nil, command.Refuse(command.CodeBuiltIn, "%s is one of attn's own views and cannot be deleted", a.View)
	}
	named, err := d.namedView(profile.ID, a.View)
	if err != nil {
		return nil, err
	}
	if named.kept == nil {
		return nil, command.Refuse(command.CodeBuiltIn, "%s is provided by plugin %s and cannot be deleted; disable or uninstall the plugin instead", a.View, named.plugin)
	}
	view := *named.kept
	closed := []protocol.ViewShownOn{}
	shown, err := d.viewShownOn(profile.ID, view.Name)
	if err != nil {
		return nil, err
	}
	for _, on := range shown {
		removed, err := d.removeViewTiles(on.DesktopID, view.Name)
		if err != nil {
			return nil, err
		}
		if len(removed) > 0 {
			closed = append(closed, on)
		}
	}
	if err := d.discardKeptViewFiles(view); err != nil {
		return nil, err
	}
	stores, err := d.deleteViewStores(view)
	if err != nil {
		return nil, err
	}
	if err := d.store.DeleteView(view, d.machineFor(view.MachineID).ID()); err != nil {
		return nil, err
	}
	d.evictViewStoreSchema(profile.ID, view.Name)
	d.noteViewsChanged()
	d.dataSets.dirtyView(profile.ID, view.Name)
	d.forgetFollowRefusal(keptViewKey{profileID: profile.ID, name: view.Name})
	d.unwatchUnfollowedFolders()
	d.removeKeptViewFolder(ctx, view)
	return protocol.ViewDeleteResult{View: view.Name, Closed: closed, Stores: stores}, nil
}

// viewShownOn is each tile of the profile's desktops that names the view.
func (d *Daemon) viewShownOn(profileID, name string) ([]protocol.ViewShownOn, error) {
	_, desktops, err := d.store.ProfileArrangement(profileID)
	if err != nil {
		return nil, err
	}
	shown := []protocol.ViewShownOn{}
	for _, desktop := range desktops {
		for _, leaf := range layouttree.TileLeaves(desktop.Tree) {
			if named, ok := profiles.ViewNamed(leaf.TileParams); ok && named == name && leaf.TileKind == string(layouttree.TileKindMarkdown) {
				shown = append(shown, protocol.ViewShownOn{DesktopID: desktop.ID, Desktop: profiles.DesktopLabel(desktop, desktops), TileID: leaf.TileID})
			}
		}
	}
	return shown, nil
}

func (d *Daemon) removeViewTiles(desktopID, name string) ([]string, error) {
	removed := []string{}
	desktop, err := d.store.EditDesktopArrangement(desktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		for _, leaf := range layouttree.TileLeaves(desktop.Tree) {
			if named, ok := profiles.ViewNamed(leaf.TileParams); ok && named == name {
				desktop.Tree, _ = layouttree.Remove(desktop.Tree, leaf.TileID)
				removed = append(removed, leaf.TileID)
			}
		}
		return desktop, nil
	})
	if err == nil && len(removed) > 0 {
		d.publishArrangementChanged(desktop.ProfileID)
	}
	return removed, err
}

// viewDesktop is the desktop ref names in the profile, the Home desktop when
// it names none.
func (d *Daemon) viewDesktop(profile profiles.Profile, ref string) (profiles.Desktop, error) {
	if strings.TrimSpace(ref) == "" {
		return d.store.GetDesktop(profiles.HomeDesktopID(profile.ID))
	}
	desktop, err := d.resolveDesktopRef(profile, ref)
	if profiles.IsNotFound(err) {
		return desktop, command.Refuse(command.CodeNotFound, "%v", err)
	}
	return desktop, err
}

// viewExists refuses a name that is neither one of attn's views nor kept.
func (d *Daemon) viewExists(profileID, name string) error {
	if views.BuiltIn(name) || d.hasPluginView(name) {
		return nil
	}
	_, kept, err := d.store.KeptView(profileID, name)
	if err == nil && !kept {
		return notKept(name)
	}
	return err
}

func (d *Daemon) runViewShow(_ context.Context, c command.Caller, a command.ViewShowArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	if err := d.viewExists(profile.ID, a.View); err != nil {
		return nil, err
	}
	desktop, err := d.viewDesktop(profile, a.Desktop)
	if err != nil {
		return nil, err
	}
	result := protocol.ViewShowResult{View: a.View, DesktopID: desktop.ID, TileID: "tile-view-" + a.View, Added: true}
	updated, err := d.store.EditDesktopArrangement(desktop.ID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		for _, leaf := range layouttree.TileLeaves(desktop.Tree) {
			if named, ok := profiles.ViewNamed(leaf.TileParams); ok && named == a.View {
				result.TileID, result.Added = leaf.TileID, false
				return desktop, nil
			}
		}
		if layouttree.HasLeaf(desktop.Tree, result.TileID) {
			result.TileID = "tile-view-" + a.View + "-" + uuid.NewString()[:8]
		}
		tile := layouttree.Node{Type: "tile", TileID: result.TileID, TileKind: string(layouttree.TileKindMarkdown), TileParams: profiles.ViewParams(a.View)}
		desktop.Tree = layouttree.FromColumns(append(layouttree.Columns(desktop.Tree), tile), func() string { return "split-" + uuid.NewString() })
		return desktop, nil
	})
	if err != nil {
		return nil, err
	}
	if result.Added {
		d.publishArrangementChanged(updated.ProfileID)
	}
	return result, nil
}

func (d *Daemon) runViewHide(_ context.Context, c command.Caller, a command.ViewHideArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	if err := d.viewExists(profile.ID, a.View); err != nil {
		return nil, err
	}
	desktop, err := d.viewDesktop(profile, a.Desktop)
	if err != nil {
		return nil, err
	}
	removed, err := d.removeViewTiles(desktop.ID, a.View)
	if err != nil {
		return nil, err
	}
	return protocol.ViewHideResult{View: a.View, DesktopID: desktop.ID, Removed: removed}, nil
}

func (d *Daemon) runViewList(_ context.Context, c command.Caller, a command.ViewListArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	kept, err := d.store.KeptViews(profile.ID)
	if err != nil {
		return nil, err
	}
	var listings []protocol.ViewListing
	for _, name := range profiles.BuiltInViews {
		listings = append(listings, protocol.ViewListing{Name: name, BuiltIn: true})
	}
	for _, pv := range d.pluginViewListings() {
		listings = append(listings, protocol.ViewListing{Name: pv.name, Plugin: protocol.Ptr(pv.plugin)})
	}
	for _, view := range kept {
		i := slices.IndexFunc(listings, func(l protocol.ViewListing) bool { return l.Name == view.Name })
		if i < 0 {
			listings = append(listings, protocol.ViewListing{Name: view.Name})
			i = len(listings) - 1
		}
		listings[i].Version = protocol.Ptr(view.Version)
		if view.Follows != "" {
			listings[i].Follows = protocol.Ptr(view.Follows)
		}
	}
	if a.View != "" {
		listings = slices.DeleteFunc(listings, func(l protocol.ViewListing) bool { return l.Name != a.View })
		if len(listings) == 0 {
			return nil, notKept(a.View)
		}
	}
	for i := range listings {
		if listings[i].Shown, err = d.viewShownOn(profile.ID, listings[i].Name); err != nil {
			return nil, err
		}
		if a.View == "" || listings[i].Version == nil {
			continue
		}
		versions, err := d.store.ViewVersions(profile.ID, listings[i].Name)
		if err != nil {
			return nil, err
		}
		listed := []protocol.ViewVersionListing{}
		for _, v := range versions {
			listing := protocol.ViewVersionListing{Version: v.Version, SavedAt: v.SavedAt.UTC().Format(time.RFC3339)}
			if v.Note != "" {
				listing.Note = protocol.Ptr(v.Note)
			}
			if v.RestoredFrom > 0 {
				listing.RestoredFrom = protocol.Ptr(v.RestoredFrom)
			}
			if v.SavedBy != "" {
				listing.SavedBy = protocol.Ptr(v.SavedBy)
			}
			listed = append(listed, listing)
		}
		listings[i].Versions = listed
	}
	return protocol.ViewListResult{Views: listings}, nil
}

func (d *Daemon) runViewExport(_ context.Context, c command.Caller, a command.ViewExportArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	view, err := d.namedView(profile.ID, a.View)
	if err != nil {
		return nil, err
	}
	files, err := d.files(profile.ID, view)
	if err != nil {
		return nil, err
	}
	texts, other := views.Exported(view.name, view.version(), files)
	result := protocol.ViewExportResult{View: view.name, Version: view.version(), Files: recordOf(texts)}
	if len(other) > 0 {
		result.Kept = other
	}
	return result, nil
}

func (d *Daemon) runViewRead(ctx context.Context, c command.Caller, a command.ViewReadArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	result := protocol.ViewReadResult{}
	var document tileDocument
	switch {
	case a.View != "":
		view, err := d.namedView(profile.ID, a.View)
		if err != nil {
			return nil, err
		}
		if view.kept != nil {
			if err := d.placeKeptView(ctx, profile.ID, view.name); err != nil {
				return nil, err
			}
			result.Version = protocol.Ptr(view.version())
		}
		if document, err = d.tileDocumentOf(profile.ID, profiles.ViewParams(view.name)); err != nil {
			return nil, err
		}
		result.View = protocol.Ptr(view.name)
	case a.Path != "":
		path, _, err := d.callerPath(ctx, c, callerFile("path", a.Path))
		if err != nil {
			return nil, err
		}
		if origin, remote := OriginOf(ctx); remote {
			document.host = origin.Host
		}
		document.path = path
	default:
		return nil, command.Refuse(command.CodeNoTarget, "pass a view's name or a view file's path")
	}
	read := protocol.TileDocumentReadMessage{Cmd: protocol.CmdTileDocumentRead, Path: document.path}
	if document.host != "" {
		read.Host = protocol.Ptr(document.host)
	}
	answer, err := Call[protocol.TileDocument](ctx, d.router(), read)
	if err != nil {
		return nil, d.tileDocumentError(document.host, err)
	}
	if answer.Error != nil {
		return nil, errors.New(*answer.Error)
	}
	if answer.View == nil {
		return nil, fmt.Errorf("%s is not a view: it opens no part of the view language", document.path)
	}
	answer.View = d.withUnkeptStoreProblem(answer.View, document, profile.ID)
	answer.View = d.scopeViewCommands(answer.View, document, profile.ID)
	kept, _ := d.keptViewOf(document)
	answer.View = d.withLiveDataSets(answer.View, kept.forProfile(profile.ID), profile.ID)
	answer.View = d.withFollowRefusal(answer.View, kept.forProfile(profile.ID))
	result.Path, result.Text = document.path, answer.Content
	result.Language, result.Problems, result.Sources, result.Values, result.Commands = answer.View.Language, answer.View.Problems, answer.View.Sources, answer.View.Values, answer.View.Commands
	for _, part := range answer.View.Parts {
		if part.Script != nil {
			result.Script = protocol.Ptr(part.Script.File)
			runs, problems := d.scriptState(profile.ID, document, part.Script.File)
			result.ScriptRuns = protocol.Ptr(runs)
			result.Problems = append(result.Problems, problems...)
		}
	}
	answers, err := d.viewAnswers(profile.ID, document)
	if err != nil {
		return nil, err
	}
	responses, _ := viewResponses(document.path, answer.View, answers, time.Now())
	result.Answers, result.Rows = responses.Answers, protocol.RecordUnknown{}
	for id, row := range responses.Rows {
		result.Rows[id] = row
	}
	return result, nil
}
