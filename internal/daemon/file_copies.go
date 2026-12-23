package daemon

import (
	"context"
	"errors"
	"fmt"
	"net/url"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/files"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

var urlScheme = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[A-Za-z][A-Za-z0-9+.-]*$`) })

type linkedFile struct{ host, path string }

func (d *Daemon) subscribeFileCopies() {
	d.home.fileCopiesUnsubscribe = d.eventBus.Subscribe(bus.Filter{FactAskOpened, FactAskAmended}, func(ev bus.Event) {
		d.home.Spawn(d, "keepAskFiles", func(ctx context.Context) { d.keepAskFiles(ctx, ev.Subject) })
	})
}

func (d *Daemon) unsubscribeFileCopies() {
	if d.home.fileCopiesUnsubscribe != nil {
		d.home.fileCopiesUnsubscribe()
		d.home.fileCopiesUnsubscribe = nil
	}
}

func (d *Daemon) keepAskFiles(ctx context.Context, askID string) {
	stored, err := d.store.GetAsk(askID)
	if errors.Is(err, store.ErrAskGone) {
		return
	}
	var shown shownAsk
	if err == nil {
		shown, err = d.readAsk(stored)
	}
	if err != nil {
		d.logf("file copies: read the links of ask %s: %v", askID, err)
		return
	}
	d.keepCopies(ctx, shown.profileID, askID, filesLinkedBy(stored))
}

// keepMissingAskFiles makes the copies that open asks lack of files on host, which is empty for the home.
func (d *Daemon) keepMissingAskFiles(ctx context.Context, host string) {
	for _, shown := range d.asks() {
		if shown.stored.Reply != nil {
			continue
		}
		missing := slices.DeleteFunc(filesLinkedBy(shown.stored), func(linked linkedFile) bool {
			if d.machineFor(linked.host).Outpost() != host {
				return true
			}
			_, held, err := d.fileCache.Kept(d.copyKey(shown.profileID, shown.stored.ID, files.Path{Host: linked.host, Path: linked.path}))
			if err != nil {
				d.logf("file copies: look for the copy of %s: %v", linked.path, err)
			}
			return held
		})
		d.keepCopies(ctx, shown.profileID, shown.stored.ID, missing)
	}
}

func askReferences(stored store.Ask) []protocol.AskReference {
	references := slices.Clone(stored.References)
	for _, amendment := range stored.Amendments {
		references = append(references, amendment.References...)
	}
	return references
}

func linkedFileOf(reference protocol.AskReference) linkedFile {
	return linkedFile{host: protocol.Deref(reference.Host), path: files.WithoutLine(reference.Path)}
}

func (l linkedFile) address() protocol.FileAddress {
	return protocol.FileAddress{Path: &protocol.PathAddress{Host: protocol.Ptr(l.host), Path: l.path}}
}

func filesLinkedBy(stored store.Ask) []linkedFile {
	var linked []linkedFile
	for _, reference := range askReferences(stored) {
		file := linkedFileOf(reference)
		if reference.Kind == protocol.AskReferenceKindFile && !slices.Contains(linked, file) {
			linked = append(linked, file)
		}
	}
	return linked
}

func (d *Daemon) keepCopies(ctx context.Context, profileID, owner string, linked []linkedFile) {
	for _, file := range linked {
		if ctx.Err() != nil {
			return
		}
		err := d.keepCopy(ctx, profileID, owner, file)
		if err != nil && ctx.Err() == nil {
			d.logf("file copies: keep %s for %s: %v", file.path, owner, err)
		}
		pausepoint.Done(pausepoint.FileCopyKept, err)
	}
}

func (d *Daemon) keepCopy(ctx context.Context, profileID, owner string, linked linkedFile) error {
	at, err := d.fileAddress(profileID, linked.address())
	if err != nil {
		return err
	}
	named, isPath := at.(files.Path)
	if !isPath {
		return nil
	}
	file, err := d.addressedFiles().Open(ctx, files.Viewer{ProfileID: profileID}, named)
	if err != nil {
		return err
	}
	info := file.Info()
	if info.LeadsTo != "" {
		return fmt.Errorf("%s is a symbolic link, and attn keeps no copy of one", info.Name)
	}
	key := d.copyKey(profileID, owner, named)
	key.Version = info.Version
	return d.fileCache.Keep(ctx, key, file)
}

func (d *Daemon) copyKey(profileID, owner string, at files.Path) files.Key {
	return files.Key{Profile: profileID, Owner: owner, Machine: d.machineFor(at.Host).ID(), Path: filepath.Clean(at.Path)}
}

func (d *Daemon) keptCopy(profileID string, shownBy *protocol.FileOwner, at files.Address, failed error) (files.Kept, bool) {
	named, isPath := at.(files.Path)
	if shownBy == nil || !isPath || !goneOrUnreachable(failed) {
		return files.Kept{}, false
	}
	owner := protocol.Deref(shownBy.AskID)
	if shownBy.SessionID != nil {
		owner = string(*shownBy.SessionID)
	}
	kept, held, err := d.fileCache.Kept(d.copyKey(profileID, owner, named))
	if err != nil {
		d.logf("file copies: look for the copy of %s: %v", named.Path, err)
	}
	return kept, held
}

func goneOrUnreachable(err error) bool {
	if none, ok := errors.AsType[*files.NoFile](err); ok {
		return !none.Irregular
	}
	_, unreachable := errors.AsType[*outpostUnreachableError](err)
	_, removed := errors.AsType[*outpostUnknownError](err)
	return unreachable || removed
}

func (d *Daemon) askIsOpen(askID string) (bool, error) {
	_, err := d.store.GetOpenAsk(askID)
	if errors.Is(err, store.ErrAskNotOpen) {
		return false, nil
	}
	return err == nil, err
}

func (d *Daemon) reportLinkedFiles(session protocol.SessionID, message string) {
	directory := d.localDirectory(d.store.Get(session))
	var paths []string
	for _, target := range ask.LinkTargets(message) {
		if path, named := chatLinkPath(directory, target); named && !slices.Contains(paths, path) {
			paths = append(paths, path)
		}
	}
	if len(paths) > 0 {
		d.enqueueHomeReport(protocol.FilesLinkedMessage{Cmd: protocol.CmdFilesLinked, SessionID: session, Paths: paths}, nil)
	}
}

// chatLinkPath is the path the app opens for a link of a chat whose agent works in directory, as links.rs resolves it.
func chatLinkPath(directory, target string) (string, bool) {
	target = strings.TrimSpace(target)
	if target == "" || strings.HasPrefix(target, "#") || strings.HasPrefix(target, "//") {
		return "", false
	}
	base := directory
	if scheme, rest, found := strings.Cut(target, ":"); found && urlScheme().MatchString(scheme) && !namesLineOfFile(target) {
		if !strings.EqualFold(scheme, "file") {
			return "", false
		}
		if authority, hasAuthority := strings.CutPrefix(rest, "//"); hasAuthority {
			host, path, _ := strings.Cut(authority, "/")
			if host != "" && !strings.EqualFold(host, "localhost") {
				return "", false
			}
			rest = path
		}
		target, base = "/"+strings.TrimPrefix(rest, "/"), "/"
	}
	if base == "" {
		return "", false
	}
	if cut := strings.IndexAny(target, "?#"); cut >= 0 {
		target = target[:cut]
	}
	if decoded, err := url.PathUnescape(target); err == nil {
		target = decoded
	}
	if !filepath.IsAbs(target) {
		target = filepath.Join(base, target)
	}
	return filepath.Clean(files.WithoutLine(target)), true
}

// namesLineOfFile tells store.go:141 from a URL, as links.rs does.
func namesLineOfFile(target string) bool {
	path := files.WithoutLine(target)
	if path == target || strings.Contains(path, "://") {
		return false
	}
	return strings.ContainsAny(path, "/") || strings.HasPrefix(path, "~") || filepath.Ext(path) != ""
}

func (d *Daemon) takeLinkedFiles(ctx context.Context, msg protocol.FilesLinkedMessage) (struct{}, error) {
	host := callerHost(ctx)
	if place := d.sessionPlace(msg.SessionID); !place.Known() || place.Outpost() != host {
		return struct{}{}, fmt.Errorf("session %s does not run on the machine that reports its files", msg.SessionID)
	}
	profileID, err := d.store.SessionProfileID(msg.SessionID)
	if err != nil {
		return struct{}{}, err
	}
	linked := make([]linkedFile, len(msg.Paths))
	for i, path := range msg.Paths {
		linked[i] = linkedFile{host: host, path: path}
	}
	d.home.Spawn(d, "keepChatFiles", func(ctx context.Context) { d.keepCopies(ctx, profileID, string(msg.SessionID), linked) })
	return struct{}{}, nil
}
