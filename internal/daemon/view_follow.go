package daemon

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/views"
)

// viewFollows watches each folder that kept views follow, once however many
// views in however many profiles follow it, and holds why the folder's files
// were last refused as a view's next version.
type viewFollows struct {
	mu       sync.Mutex
	watchers map[string]*notebook.Watcher
	refused  map[keptViewKey]string
	running  map[string]chan struct{}
	dirty    map[string]bool
}

// startViewFollows watches the folders kept views follow, and saves what
// changed in them while the daemon was not watching.
func (d *Daemon) startViewFollows() {
	followed, err := d.store.FollowedViews()
	if err != nil {
		d.logf("followed views: %v", err)
		return
	}
	for _, view := range followed {
		d.watchFollowedFolder(view.Follows)
	}
	if len(followed) > 0 {
		d.life.Go("reloadFollowedViews", func() {
			for _, view := range followed {
				d.reloadFollowedLogged(d.life.Context(), view)
			}
		})
	}
}

func (d *Daemon) watchFollowedFolder(folder string) {
	follows := &d.viewFollows
	follows.mu.Lock()
	defer follows.mu.Unlock()
	select {
	case <-d.life.Done():
		return
	default:
	}
	if follows.watchers[folder] != nil {
		return
	}
	followed, err := d.store.FollowedViews()
	if err != nil {
		d.logf("followed views: %v", err)
		return
	}
	if !slices.ContainsFunc(followed, func(v store.KeptView) bool { return v.Follows == folder }) {
		return
	}
	if follows.watchers == nil {
		follows.watchers = map[string]*notebook.Watcher{}
	}
	follows.watchers[folder] = d.folderWatch(d.clock, folder,
		func([]string) { d.scheduleFollowedFolderChange(folder) },
		func(err error) { d.logf("follow %s: %v", folder, err) })
}

func (d *Daemon) rewatchFollowedFolder(ctx context.Context, folder string) error {
	follows := &d.viewFollows
	follows.mu.Lock()
	w := follows.watchers[folder]
	delete(follows.watchers, folder)
	follows.mu.Unlock()
	_ = w.Close()
	defer d.watchFollowedFolder(folder)
	for {
		follows.mu.Lock()
		done := follows.running[folder]
		follows.mu.Unlock()
		if done == nil {
			break
		}
		select {
		case <-done:
		case <-ctx.Done():
			return ctx.Err()
		}
	}
	return nil
}

// unwatchUnfollowedFolders stops watching each folder no kept view follows.
func (d *Daemon) unwatchUnfollowedFolders() {
	follows := &d.viewFollows
	follows.mu.Lock()
	followed, err := d.store.FollowedViews()
	if err != nil {
		follows.mu.Unlock()
		d.logf("followed views: %v", err)
		return
	}
	var stale []*notebook.Watcher
	for folder, w := range follows.watchers {
		if !slices.ContainsFunc(followed, func(v store.KeptView) bool { return v.Follows == folder }) {
			delete(follows.watchers, folder)
			stale = append(stale, w)
		}
	}
	follows.mu.Unlock()
	for _, w := range stale {
		_ = w.Close()
	}
}

func (d *Daemon) stopViewFollows() {
	follows := &d.viewFollows
	follows.mu.Lock()
	watchers := follows.watchers
	follows.watchers = nil
	follows.mu.Unlock()
	for _, w := range watchers {
		_ = w.Close()
	}
}

func (d *Daemon) scheduleFollowedFolderChange(folder string) {
	follows := &d.viewFollows
	follows.mu.Lock()
	if follows.running[folder] != nil {
		if follows.dirty == nil {
			follows.dirty = map[string]bool{}
		}
		follows.dirty[folder] = true
		follows.mu.Unlock()
		return
	}
	if follows.running == nil {
		follows.running = map[string]chan struct{}{}
	}
	done := make(chan struct{})
	follows.running[folder] = done
	follows.mu.Unlock()

	finish := func() {
		follows.mu.Lock()
		if follows.running[folder] == done {
			delete(follows.running, folder)
		}
		delete(follows.dirty, folder)
		follows.mu.Unlock()
		close(done)
	}
	if !d.life.Go("followedFolderChanged", func() {
		finished := false
		defer func() {
			if !finished {
				finish()
			}
		}()
		for {
			d.followedFolderChanged(folder)
			follows.mu.Lock()
			if !follows.dirty[folder] || d.life.Context().Err() != nil {
				if follows.running[folder] == done {
					delete(follows.running, folder)
				}
				delete(follows.dirty, folder)
				finished = true
				follows.mu.Unlock()
				close(done)
				return
			}
			delete(follows.dirty, folder)
			follows.mu.Unlock()
		}
	}) {
		finish()
	}
}

func (d *Daemon) followedFolderChanged(folder string) {
	followed, err := d.store.FollowedViews()
	if err != nil {
		d.logf("followed views: %v", err)
		return
	}
	for _, view := range followed {
		if view.Follows == folder {
			d.reloadFollowedLogged(d.life.Context(), view)
		}
	}
}

func (d *Daemon) reloadFollowedLogged(ctx context.Context, view store.KeptView) {
	if _, _, err := d.reloadFollowed(ctx, view); err != nil {
		d.logf("kept view %s follows %s: %v", view.Name, view.Follows, err)
	}
}

// reloadFollowed saves the files of the folder view follows as its next
// version when they differ from its newest, and answers its newest version
// and whether this saved it. A folder with problems is refused, and the
// view's tiles show why beside its last good version.
func (d *Daemon) reloadFollowed(ctx context.Context, view store.KeptView) (int, bool, error) {
	defer pausepoint.At(pausepoint.ViewFollowReloadDone)
	key := keptViewKey{profileID: view.ProfileID, name: view.Name}
	files, err := d.followedFiles(ctx, view.Follows)
	pausepoint.At(pausepoint.ViewFollowRead)
	now, stillFollowing, checkErr := d.noteFollowRefusalIfFollowing(key, view.Follows, err)
	if checkErr != nil {
		return view.Version, false, checkErr
	}
	if !stillFollowing {
		return view.Version, false, nil
	}
	view = now
	if err != nil {
		return view.Version, false, refusedView(err)
	}
	for {
		newest, err := d.store.ViewFiles(view.ProfileID, view.Name, view.Version)
		if err != nil {
			return view.Version, false, err
		}
		if sameViewFiles(newest, files) {
			return view.Version, false, nil
		}
		saved := store.ViewVersion{Note: "from " + view.Follows, SavedAt: time.Now()}
		version, err := d.store.SaveFollowedViewVersion(view.ProfileID, view.Name, view.Version, view.Follows, viewMachine(files, view.MachineID, d.machineFor("").ID()), saved, files)
		if errors.Is(err, store.ErrStaleView) {
			files, err = d.followedFiles(ctx, view.Follows)
			now, stillFollowing, checkErr := d.noteFollowRefusalIfFollowing(key, view.Follows, err)
			if checkErr != nil {
				return view.Version, false, checkErr
			}
			if !stillFollowing {
				return view.Version, false, nil
			}
			view = now
			if err != nil {
				return view.Version, false, refusedView(err)
			}
			continue
		}
		if err != nil {
			return view.Version, false, err
		}
		d.noteViewsChanged()
		d.dataSets.dirtyView(view.ProfileID, view.Name)
		d.replaced(ctx, view)
		return version, true, nil
	}
}

// followedFiles is the next version the folder's files make, or the
// refusal that says what to fix.
func (d *Daemon) followedFiles(ctx context.Context, folder string) (views.Files, error) {
	info, err := os.Stat(folder)
	if err != nil {
		return nil, err
	}
	if !info.IsDir() {
		return nil, command.Refuse(command.CodeHasProblems, "%s is not a folder", folder)
	}
	viewFile := filepath.Join(folder, views.ViewFile)
	if fileInfo, err := os.Stat(viewFile); err == nil && fileInfo.IsDir() {
		return nil, command.Refuse(command.CodeHasProblems, "%s is a folder, not a file", viewFile)
	}
	read, err := d.readViewFolder(ctx, protocol.ViewFolderReadMessage{Cmd: protocol.CmdViewFolderRead, Path: viewFile})
	if err != nil {
		return nil, err
	}
	if read.Bytes > views.MaxBytes {
		return nil, command.Refuse(command.CodeTooLarge, "the view's files hold %d bytes, more than the %d a view keeps", read.Bytes, views.MaxBytes)
	}
	files, err := decodedViewFiles(stringsOf(read.Files))
	if err != nil {
		return nil, err
	}
	return views.Followed(files, d.on(setting.ScriptedTilesEnabled))
}

func sameViewFiles(a map[string][]byte, b views.Files) bool {
	return maps.EqualFunc(a, b, bytes.Equal)
}

func followRefusalReason(err error) string {
	var refused *views.Refusal
	switch {
	case errors.As(err, &refused) && len(refused.Problems) > 0:
		var lines []string
		for _, problem := range refused.Problems {
			lines = append(lines, fmt.Sprintf("line %d: %s %s", problem.Line, problem.Text, problem.Fix))
		}
		return strings.Join(lines, "\n")
	case err != nil:
		return err.Error()
	default:
		return ""
	}
}

func (d *Daemon) setFollowRefusalLocked(key keptViewKey, why string) bool {
	follows := &d.viewFollows
	if follows.refused[key] == why {
		return false
	}
	if why == "" {
		delete(follows.refused, key)
	} else {
		if follows.refused == nil {
			follows.refused = map[keptViewKey]string{}
		}
		follows.refused[key] = why
	}
	return true
}

func (d *Daemon) bumpFollowRefusalTiles(key keptViewKey) {
	delivery := &d.desktopTiles
	delivery.mu.Lock()
	for _, held := range delivery.documents {
		if held.kept == key && held.serial > 0 {
			held.serial++
		}
	}
	delivery.mu.Unlock()
	d.nudgeDesktopTileContent()
}

func (d *Daemon) noteFollowRefusalIfFollowing(key keptViewKey, expectedFollows string, err error) (store.KeptView, bool, error) {
	why := followRefusalReason(err)
	follows := &d.viewFollows
	follows.mu.Lock()
	now, kept, checkErr := d.store.KeptView(key.profileID, key.name)
	if checkErr != nil || !kept || now.Follows != expectedFollows {
		follows.mu.Unlock()
		return store.KeptView{}, false, checkErr
	}
	changed := d.setFollowRefusalLocked(key, why)
	follows.mu.Unlock()
	if changed {
		d.bumpFollowRefusalTiles(key)
	}
	return now, true, nil
}

// noteFollowRefusal holds why the folder a view follows was refused, or
// that it no longer is, and redraws the view's tiles when that changed.
func (d *Daemon) noteFollowRefusal(key keptViewKey, err error) {
	why := followRefusalReason(err)
	follows := &d.viewFollows
	follows.mu.Lock()
	changed := d.setFollowRefusalLocked(key, why)
	follows.mu.Unlock()
	if changed {
		d.bumpFollowRefusalTiles(key)
	}
}

func (d *Daemon) forgetFollowRefusal(key keptViewKey) {
	follows := &d.viewFollows
	follows.mu.Lock()
	delete(follows.refused, key)
	follows.mu.Unlock()
}

func (d *Daemon) forgetProfileFollowRefusals(profileID string) {
	follows := &d.viewFollows
	follows.mu.Lock()
	for key := range follows.refused {
		if key.profileID == profileID {
			delete(follows.refused, key)
		}
	}
	follows.mu.Unlock()
}

// withFollowRefusal adds to the view kept as key why the folder it follows
// was last refused, so its tile says it shows its last good version.
func (d *Daemon) withFollowRefusal(view *protocol.ViewDocument, key keptViewKey) *protocol.ViewDocument {
	if view == nil || key.name == "" {
		return view
	}
	follows := &d.viewFollows
	follows.mu.Lock()
	why := follows.refused[key]
	follows.mu.Unlock()
	if why == "" {
		return view
	}
	shown := *view
	shown.Problems = append(slices.Clone(view.Problems), protocol.ViewProblem{
		Text: "This is the last good version. The folder it follows has a problem to fix:",
		Fix:  why,
	})
	return &shown
}

// followedFolder is the folder on the home's machine that the caller's path
// names, the folder itself or its view file.
func (d *Daemon) followedFolder(ctx context.Context, c command.Caller, value string) (string, error) {
	if callerHost(ctx) != "" {
		return "", command.Refuse(command.CodeNotHome, "a view follows a folder on the home's machine, and this session runs on another machine")
	}
	path, _, err := d.callerPath(ctx, c, callerFile("path", value))
	if err != nil {
		return "", err
	}
	path = filepath.Clean(path)
	info, err := os.Stat(path)
	if err != nil {
		return "", err
	}
	if !info.IsDir() {
		if filepath.Base(path) != views.ViewFile {
			return "", command.Refuse(command.CodeHasProblems, "%s is not a view.md or a folder holding one", path)
		}
		path = filepath.Dir(path)
	}
	return path, nil
}

func (d *Daemon) runViewFollow(ctx context.Context, c command.Caller, a command.ViewFollowArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	view, err := d.namedView(profile.ID, a.View)
	if err != nil {
		return nil, err
	}
	if view.kept == nil || view.builtIn || view.kept.OverridesPlugin != "" {
		return nil, command.Refuse(command.CodeBuiltIn, "%s is not a view this profile keeps but one attn or a plugin ships", view.name)
	}
	key := keptViewKey{profileID: profile.ID, name: view.name}
	if a.Stop {
		if err := d.store.SetViewFollows(profile.ID, view.name, ""); err != nil {
			return nil, err
		}
		d.noteFollowRefusal(key, nil)
		d.unwatchUnfollowedFolders()
		return protocol.ViewFollowResult{View: view.name, Version: view.version()}, nil
	}
	if a.Path == "" {
		return nil, command.Refuse(command.CodeNoTarget, "pass the folder to follow, or stop")
	}
	folder, err := d.followedFolder(ctx, c, a.Path)
	if err != nil {
		return nil, err
	}
	if _, err := d.followedFiles(ctx, folder); err != nil {
		return nil, refusedView(err)
	}
	if err := d.store.SetViewFollows(profile.ID, view.name, folder); err != nil {
		return nil, err
	}
	d.unwatchUnfollowedFolders()
	d.watchFollowedFolder(folder)
	kept := *view.kept
	kept.Follows = folder
	version, _, err := d.reloadFollowed(ctx, kept)
	if err != nil {
		return nil, err
	}
	return protocol.ViewFollowResult{View: view.name, Follows: protocol.Ptr(folder), Version: version}, nil
}

func (d *Daemon) runViewReload(ctx context.Context, c command.Caller, a command.ViewReloadArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	view, kept, err := d.store.KeptView(profile.ID, a.View)
	if err != nil {
		return nil, err
	}
	if !kept {
		return nil, notKept(a.View)
	}
	if view.Follows == "" {
		return nil, command.Refuse(command.CodeNotFollowing, "%s follows no folder", view.Name)
	}
	if err := d.rewatchFollowedFolder(ctx, view.Follows); err != nil {
		return nil, err
	}
	version, saved, err := d.reloadFollowed(ctx, view)
	if err != nil {
		return nil, err
	}
	return protocol.ViewReloadResult{View: view.Name, Follows: view.Follows, Version: version, Saved: saved}, nil
}

func (d *Daemon) runViewRename(ctx context.Context, c command.Caller, a command.ViewRenameArgs) (any, error) {
	profile, err := d.viewsProfile(c)
	if err != nil {
		return nil, err
	}
	named, err := d.namedView(profile.ID, a.View)
	if err != nil {
		return nil, err
	}
	if named.kept == nil || named.builtIn || named.kept.OverridesPlugin != "" {
		return nil, command.Refuse(command.CodeBuiltIn, "%s is one attn or a plugin ships, and keeps its name", named.name)
	}
	if err := views.CheckName(a.Name); err != nil {
		return nil, refusedView(err)
	}
	if d.hasPluginView(a.Name) {
		return nil, command.Refuse(command.CodeExists, "a plugin ships a view %s", a.Name)
	}
	view := *named.kept
	if stores, err := d.viewStoreSets(view); err != nil {
		return nil, err
	} else if len(stores) > 0 {
		return nil, command.Refuse(command.CodeHasStore, "%s keeps the store %s, which other views read by the view's name", view.Name, strings.Join(stores, ", "))
	}
	if err := d.store.RenameView(profile.ID, view.Name, a.Name); errors.Is(err, store.ErrViewExists) {
		return nil, command.Refuse(command.CodeExists, "this profile already keeps a view %s", a.Name)
	} else if err != nil {
		return nil, err
	}
	if err := d.renameViewTiles(profile.ID, view.Name, a.Name); err != nil {
		return nil, err
	}
	from := keptViewKey{profileID: profile.ID, name: view.Name}
	d.forgetFollowRefusal(from)
	for _, name := range []string{view.Name, a.Name} {
		d.evictViewStoreSchema(profile.ID, name)
		d.dataSets.dirtyView(profile.ID, name)
	}
	d.noteViewsChanged()
	if err := d.placeKeptView(ctx, profile.ID, a.Name); err != nil {
		d.logf("kept view %s: %v", a.Name, err)
	} else {
		d.removeKeptViewFolder(ctx, view)
	}
	version := view.Version
	if view.Follows != "" {
		view.Name = a.Name
		if reloaded, _, err := d.reloadFollowed(ctx, view); err != nil {
			d.logf("kept view %s follows %s: %v", view.Name, view.Follows, err)
		} else {
			version = reloaded
		}
	}
	return protocol.ViewRenameResult{View: a.Name, From: named.name, Version: version}, nil
}

// viewStoreSets is the sets of the stores the kept view owns.
func (d *Daemon) viewStoreSets(view store.KeptView) ([]string, error) {
	collections, err := d.store.ListDocumentCollections()
	if err != nil {
		return nil, err
	}
	owner := viewStore{profileID: view.ProfileID, view: view.Name}
	var sets []string
	for _, collection := range collections {
		if set, ours := strings.CutPrefix(collection.Collection, owner.view+"_"); ours && collection.Namespace == owner.namespace() {
			sets = append(sets, set)
		}
	}
	return sets, nil
}

// renameViewTiles makes each tile of the profile's desktops that shows the
// view from show it as to, where it is.
func (d *Daemon) renameViewTiles(profileID, from, to string) error {
	shown, err := d.viewShownOn(profileID, from)
	if err != nil {
		return err
	}
	for _, on := range shown {
		if _, err := d.store.EditDesktopArrangement(on.DesktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
			desktop.Tree, _ = layouttree.UpdateTileParams(desktop.Tree, on.TileID, profiles.ViewParams(to))
			return desktop, nil
		}); err != nil {
			return fmt.Errorf("show %s on desktop %s: %w", to, on.Desktop, err)
		}
	}
	if len(shown) > 0 {
		d.publishArrangementChanged(profileID)
	}
	return nil
}
