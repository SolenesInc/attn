package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	posixpath "path"
	"path/filepath"
	"slices"
	"strconv"
	"strings"

	"golang.org/x/text/unicode/norm"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attnsync/lib/attnsync"
)

func (d *Daemon) handleDocConvert(client *wsClient, msg *protocol.DocConvertMessage) {
	profileID := client.selectedProfile()
	trusted := client.isTrustedAppClient()
	rawHost := strings.TrimSpace(protocol.Deref(msg.Host))
	rawPath := strings.TrimSpace(msg.Path)
	target := msg.Target

	d.life.Go("handleDocConvert", func() {
		fail := func(err error) {
			d.sendToClient(client, protocol.DocConvertResultMessage{
				Event:     protocol.EventDocConvertResult,
				RequestID: msg.RequestID,
				Success:   false,
				Error:     protocol.Ptr(err.Error()),
			})
		}

		if (rawHost != "" || filepath.IsAbs(rawPath)) && !trusted {
			fail(errors.New("converting a document outside the Notebook requires the authenticated attn app client"))
			return
		}
		backing, err := d.resolveDocBacking(profileID, rawHost, rawPath, "")
		if err != nil {
			fail(err)
			return
		}
		if !trusted && !backing.IsNotebook() {
			fail(errors.New("converting a document outside the Notebook requires the authenticated attn app client"))
			return
		}
		local, ok := backing.(localDocBacking)
		if !ok {
			fail(errors.New("in-place conversion is only supported for local files; use Copy to Notebook instead"))
			return
		}

		var converted localDocBacking
		switch target {
		case protocol.DocConvertTargetMarkdown:
			converted, err = d.convertAttnDocToMarkdown(d.life.Context(), profileID, local)
		case protocol.DocConvertTargetAttndoc:
			converted, err = d.convertMarkdownToAttnDoc(d.life.Context(), local)
		default:
			err = fmt.Errorf("unsupported conversion target %q", target)
		}
		if err != nil {
			fail(err)
			return
		}
		if err := d.moveFileTiles(profileID, local.abs, converted.abs); err != nil {
			d.logf("doc convert: tiles showing %s stay on it: %v", local.abs, err)
		}
		path := converted.Display()
		if filepath.IsAbs(rawPath) {
			path = converted.abs
		}
		d.sendToClient(client, protocol.DocConvertResultMessage{
			Event:     protocol.EventDocConvertResult,
			RequestID: msg.RequestID,
			Success:   true,
			Path:      protocol.Ptr(path),
		})
	})
}

func (d *Daemon) convertAttnDocToMarkdown(ctx context.Context, profileID string, src localDocBacking) (localDocBacking, error) {
	if !attndoc.IsAttnDocPath(src.rel) {
		return localDocBacking{}, fmt.Errorf("%s is not an .attndoc file", src.Display())
	}
	targetRel := swapDocExt(src.rel, ".md")
	targetBacking := src.Move(targetRel).(localDocBacking)
	fsStore := src.fs()

	if exists, err := fsStore.Exists(targetRel); err != nil {
		return localDocBacking{}, err
	} else if exists {
		return localDocBacking{}, fmt.Errorf("target file already exists: %s", targetBacking.Display())
	}

	bd := d.holdExistingBlockDoc(profileID, src.Key())
	if bd != nil {
		bd.mu.Lock()
		defer func() {
			bd.mu.Unlock()
			d.releaseBlockDoc(bd)
		}()
	}

	raw, exists, err := src.Read(ctx)
	if err != nil {
		return localDocBacking{}, err
	}
	if !exists {
		return localDocBacking{}, fmt.Errorf("%s not found", src.Display())
	}
	srcHash := notebook.Hash([]byte(raw))

	parsed := attndoc.ParseTolerant([]byte(raw))
	if parsed.RawFallback {
		return localDocBacking{}, fmt.Errorf("cannot convert %s while it has parse or conflict errors (%s)", src.Display(), parsed.Reason)
	}
	exportedMD := attndoc.ExportMarkdown(parsed.Doc)

	var writeErr error
	d.mutateRoot(src.root, func() []notebook.SelfWrite {
		curBytes, err := os.ReadFile(src.abs)
		if err != nil {
			writeErr = err
			return nil
		}
		if notebook.Hash(curBytes) != srcHash {
			writeErr = fmt.Errorf("%s changed concurrently during conversion", src.Display())
			return nil
		}
		newHash, conflict, err := fsStore.Write(targetRel, []byte(exportedMD), "")
		if err != nil {
			writeErr = err
			return nil
		}
		if conflict != nil {
			writeErr = fmt.Errorf("target file already exists: %s", targetBacking.Display())
			return nil
		}
		if err := os.Remove(src.abs); err != nil && !os.IsNotExist(err) {
			_ = os.Remove(targetBacking.abs)
			writeErr = err
			return nil
		}
		return []notebook.SelfWrite{{Rel: targetRel, Hash: newHash}}
	})
	if writeErr != nil {
		return localDocBacking{}, writeErr
	}

	_ = d.profileStore(profileID).DeleteAttnDocSidecar(src.Key())
	if bd != nil {
		d.closeBlockDocMembersLocked(bd, "document was converted")
	}
	d.broadcastFsChanged(src.root, originUI, src.rel, targetRel)
	return targetBacking, nil
}

func (d *Daemon) convertMarkdownToAttnDoc(ctx context.Context, src localDocBacking) (localDocBacking, error) {
	if !strings.EqualFold(posixpath.Ext(src.rel), ".md") {
		return localDocBacking{}, fmt.Errorf("%s is not a .md file", src.Display())
	}
	targetRel := swapDocExt(src.rel, attndoc.FileExt)
	targetBacking := src.Move(targetRel).(localDocBacking)
	fsStore := src.fs()

	if exists, err := fsStore.Exists(targetRel); err != nil {
		return localDocBacking{}, err
	} else if exists {
		return localDocBacking{}, fmt.Errorf("target file already exists: %s", targetBacking.Display())
	}

	err := d.replaceLiveDocBacking(src, func(live *livedoc.Document) error {
		if err := refuseReviewState(src.Display(), live); err != nil {
			return err
		}
		raw, exists, err := src.Read(ctx)
		if err != nil {
			return err
		}
		if !exists {
			return fmt.Errorf("%s not found", src.Display())
		}

		docJSON, err := attndoc.MarshalCanonical(attndoc.ImportMarkdown(raw))
		if err != nil {
			return fmt.Errorf("marshal attn doc: %w", err)
		}

		curSHA := notebook.Hash([]byte(raw))
		var writeErr error
		d.mutateRoot(src.root, func() []notebook.SelfWrite {
			curBytes, err := os.ReadFile(src.abs)
			if err != nil {
				writeErr = err
				return nil
			}
			if notebook.Hash(curBytes) != curSHA {
				writeErr = fmt.Errorf("%s changed concurrently during conversion", src.Display())
				return nil
			}
			newHash, conflict, err := fsStore.Write(targetRel, docJSON, "")
			if err != nil {
				writeErr = err
				return nil
			}
			if conflict != nil {
				writeErr = fmt.Errorf("target file already exists: %s", targetBacking.Display())
				return nil
			}
			if err := os.Remove(src.abs); err != nil && !os.IsNotExist(err) {
				_ = os.Remove(targetBacking.abs)
				writeErr = err
				return nil
			}
			return []notebook.SelfWrite{{Rel: targetRel, Hash: newHash}}
		})
		return writeErr
	})
	if err != nil {
		return localDocBacking{}, err
	}

	d.broadcastFsChanged(src.root, originUI, src.rel, targetRel)
	return targetBacking, nil
}

func refuseReviewState(name string, live *livedoc.Document) error {
	if n := len(live.Threads); n > 0 {
		return fmt.Errorf("cannot convert %s: it has %d comment thread(s), which an attn doc cannot keep", name, n)
	}
	if n := len(live.Suggestions); n > 0 {
		return fmt.Errorf("cannot convert %s: it has %d pending suggestion(s); accept or dismiss them first", name, n)
	}
	if len(live.Tombstones) > 0 {
		return fmt.Errorf("cannot convert %s: an unreviewed edit removed text from it; keep or revert the edit first", name)
	}
	return nil
}

func (d *Daemon) handleDocCopyToNotebook(client *wsClient, msg *protocol.DocCopyToNotebookMessage) {
	profileID := client.selectedProfile()
	trusted := client.isTrustedAppClient()
	rawHost := strings.TrimSpace(protocol.Deref(msg.Host))
	rawPath := strings.TrimSpace(msg.Path)
	requestedDest := strings.TrimSpace(protocol.Deref(msg.NotebookPath))

	d.life.Go("handleDocCopyToNotebook", func() {
		fail := func(err error) {
			d.sendToClient(client, protocol.DocCopyToNotebookResultMessage{
				Event:     protocol.EventDocCopyToNotebookResult,
				RequestID: msg.RequestID,
				Success:   false,
				Error:     protocol.Ptr(err.Error()),
			})
		}

		if !trusted {
			fail(errors.New("copying a repository document to the Notebook requires the authenticated attn app client"))
			return
		}
		sourceBacking, err := d.resolveDocBacking(profileID, rawHost, rawPath, "")
		if err != nil {
			fail(err)
			return
		}
		if !strings.EqualFold(posixpath.Ext(sourceBacking.Path()), ".md") {
			fail(fmt.Errorf("%s is not a Markdown file", sourceBacking.Display()))
			return
		}
		if sourceBacking.IsNotebook() {
			fail(errors.New("document is already in the Notebook; convert it in place instead"))
			return
		}

		d.withOpenLiveDocBacking(sourceBacking, func(ld *liveDoc) {
			ld.writeOutNow()
		})

		ctx := d.life.Context()
		content, exists, err := sourceBacking.Read(ctx)
		if err != nil {
			fail(err)
			return
		}
		if !exists {
			fail(fmt.Errorf("%s not found", sourceBacking.Display()))
			return
		}

		docJSON, err := attndoc.MarshalCanonical(attndoc.ImportMarkdown(content))
		if err != nil {
			fail(fmt.Errorf("marshal attn doc: %w", err))
			return
		}

		nbRoot, err := d.notebookRoot(profileID)
		if err != nil {
			fail(err)
			return
		}
		nbFS := d.fsStore(nbRoot)
		notebookRel, err := chooseNotebookCopyPath(nbFS, sourceBacking.Path(), requestedDest)
		if err != nil {
			fail(err)
			return
		}

		var writeErr error
		d.mutateRoot(nbRoot, func() []notebook.SelfWrite {
			newHash, conflict, err := nbFS.Write(notebookRel, docJSON, "")
			if err != nil {
				writeErr = err
				return nil
			}
			if conflict != nil {
				writeErr = fmt.Errorf("notebook target already exists: %s", notebookRel)
				return nil
			}
			return []notebook.SelfWrite{{Rel: notebookRel, Hash: newHash}}
		})
		if writeErr != nil {
			fail(writeErr)
			return
		}

		d.broadcastFsChanged(nbRoot, originUI, notebookRel)
		d.sendToClient(client, protocol.DocCopyToNotebookResultMessage{
			Event:        protocol.EventDocCopyToNotebookResult,
			RequestID:    msg.RequestID,
			Success:      true,
			NotebookPath: protocol.Ptr(notebookRel),
		})
	})
}

func (d *Daemon) handleDocExportMarkdown(client *wsClient, msg *protocol.DocExportMarkdownMessage) {
	profileID := client.selectedProfile()
	trusted := client.isTrustedAppClient()
	rawHost := strings.TrimSpace(protocol.Deref(msg.Host))
	rawPath := strings.TrimSpace(msg.Path)

	d.life.Go("handleDocExportMarkdown", func() {
		fail := func(err error) {
			d.sendToClient(client, protocol.DocExportMarkdownResultMessage{
				Event:     protocol.EventDocExportMarkdownResult,
				RequestID: msg.RequestID,
				Success:   false,
				Error:     protocol.Ptr(err.Error()),
			})
		}

		if (rawHost != "" || filepath.IsAbs(rawPath)) && !trusted {
			fail(errors.New("exporting a document outside the Notebook requires the authenticated attn app client"))
			return
		}
		backing, err := d.resolveDocBacking(profileID, rawHost, rawPath, "")
		if err != nil {
			fail(err)
			return
		}
		if !trusted && !backing.IsNotebook() {
			fail(errors.New("exporting a document outside the Notebook requires the authenticated attn app client"))
			return
		}
		if !attndoc.IsAttnDocPath(backing.Path()) {
			fail(fmt.Errorf("%s is not an .attndoc file", backing.Display()))
			return
		}
		raw, exists, err := backing.Read(d.life.Context())
		if err != nil {
			fail(err)
			return
		}
		if !exists {
			fail(fmt.Errorf("%s not found", backing.Display()))
			return
		}
		parsed := attndoc.ParseTolerant([]byte(raw))
		if parsed.RawFallback {
			fail(fmt.Errorf("cannot export %s while it has parse or conflict errors (%s)", backing.Display(), parsed.Reason))
			return
		}
		md := attndoc.ExportMarkdown(parsed.Doc)
		d.sendToClient(client, protocol.DocExportMarkdownResultMessage{
			Event:     protocol.EventDocExportMarkdownResult,
			RequestID: msg.RequestID,
			Success:   true,
			Markdown:  protocol.Ptr(md),
		})
	})
}

func (d *Daemon) autoMergeNotebookAttnDocConflicts(root string, rels []string) {
	for _, rel := range rels {
		if !attnsync.IsConflict(rel) || !attndoc.IsAttnDocPath(rel) {
			continue
		}
		normRel := norm.NFC.String(filepath.ToSlash(rel))
		merged, conflictIDs, err := d.mergeNotebookAttnDocConflict(root, normRel)
		if err != nil {
			d.logf("Attn doc conflict merge %s: %v", normRel, err)
			continue
		}
		if merged && len(conflictIDs) > 0 {
			origRel := notebookConflictOriginal(normRel)
			if err := d.notifyNotebookAttnDocConflict("", root, origRel, normRel, len(conflictIDs)); err != nil {
				d.logf("Attn doc conflict notification %s: %v", origRel, err)
			}
		}
	}
}

func (d *Daemon) mergeNotebookAttnDocConflict(root, conflictRel string) (bool, []string, error) {
	conflictRel = norm.NFC.String(filepath.ToSlash(conflictRel))
	if !attnsync.IsConflict(conflictRel) || !attndoc.IsAttnDocPath(conflictRel) {
		return false, nil, nil
	}
	origRel := notebookConflictOriginal(conflictRel)
	cleanOrigRel, err := fsdoc.CleanPath(origRel)
	if err != nil {
		return false, nil, err
	}
	cleanConflictRel, err := fsdoc.CleanPath(conflictRel)
	if err != nil {
		return false, nil, err
	}

	conflictAbs := filepath.Join(root, filepath.FromSlash(cleanConflictRel))
	origAbs := filepath.Join(root, filepath.FromSlash(cleanOrigRel))
	fsStore := d.fsStore(root)

	var (
		merged      bool
		conflictIDs []string
		mergeErr    error
	)

	d.mutateRoot(root, func() []notebook.SelfWrite {
		conflictBytes, err := os.ReadFile(conflictAbs)
		if err != nil {
			if os.IsNotExist(err) {
				return nil
			}
			mergeErr = err
			return nil
		}
		parsedConflict := attndoc.ParseTolerant(conflictBytes)
		if parsedConflict.RawFallback {
			mergeErr = fmt.Errorf("conflict copy %s has raw fallback (%s)", cleanConflictRel, parsedConflict.Reason)
			return nil
		}

		origBytes, origErr := os.ReadFile(origAbs)
		if origErr != nil {
			if !os.IsNotExist(origErr) {
				mergeErr = origErr
				return nil
			}
			canonical, err := attndoc.MarshalCanonical(parsedConflict.Doc)
			if err != nil {
				mergeErr = err
				return nil
			}
			newHash, conflict, err := fsStore.Write(cleanOrigRel, canonical, "")
			if err != nil {
				mergeErr = err
				return nil
			}
			if conflict != nil {
				mergeErr = fmt.Errorf("original %s appeared concurrently", cleanOrigRel)
				return nil
			}
			_ = os.Remove(conflictAbs)
			merged = true
			return []notebook.SelfWrite{{Rel: cleanOrigRel, Hash: newHash}}
		}

		parsedOrig := attndoc.ParseTolerant(origBytes)
		if parsedOrig.RawFallback {
			mergeErr = fmt.Errorf("original %s has raw fallback (%s)", cleanOrigRel, parsedOrig.Reason)
			return nil
		}

		mergedDoc, ids := attndoc.MergeTwoWayConflict(parsedOrig.Doc, parsedConflict.Doc)
		canonical, err := attndoc.MarshalCanonical(mergedDoc)
		if err != nil {
			mergeErr = err
			return nil
		}
		baseHash := notebook.Hash(origBytes)
		newHash, conflict, err := fsStore.Write(cleanOrigRel, canonical, baseHash)
		if err != nil {
			mergeErr = err
			return nil
		}
		if conflict != nil {
			mergeErr = fmt.Errorf("original %s changed concurrently during merge", cleanOrigRel)
			return nil
		}
		if err := os.Remove(conflictAbs); err != nil && !os.IsNotExist(err) {
			mergeErr = err
			return nil
		}
		merged = true
		conflictIDs = ids
		return []notebook.SelfWrite{{Rel: cleanOrigRel, Hash: newHash}}
	})

	if mergeErr != nil {
		return false, nil, mergeErr
	}
	if !merged {
		return false, nil, nil
	}

	d.reloadOpenBlockDocsForPath(origAbs)
	d.broadcastFsChanged(root, originExternal, cleanOrigRel, cleanConflictRel)
	return true, conflictIDs, nil
}

func (d *Daemon) notifyNotebookAttnDocConflict(folder, root, origRel, conflictRel string, conflictCount int) error {
	var users []string
	if folder != "" {
		d.notebookSync.mu.Lock()
		users = slices.Clone(d.notebookSync.disk.Folders[folder].Profiles)
		d.notebookSync.mu.Unlock()
	}
	if len(users) == 0 {
		cleanRoot := filepath.Clean(root)
		if profiles, err := d.store.ListProfiles(false); err == nil {
			for _, p := range profiles {
				if p.DeletedAt != "" {
					continue
				}
				if nbRoot, err := d.notebookRoot(p.ID); err == nil && filepath.Clean(nbRoot) == cleanRoot {
					users = append(users, p.ID)
				}
			}
		}
	}
	for _, profileID := range users {
		sum := sha256.Sum256([]byte(profileID + "\x00" + root + "\x00" + conflictRel))
		_, inserted, err := d.store.EnsureNotification(store.NotificationRecord{
			ID:         "notebook-conflict-" + hex.EncodeToString(sum[:]),
			Kind:       "notebook_sync_conflict",
			Severity:   store.NotificationWarning,
			Title:      "Attn doc sync conflict merged",
			Body:       fmt.Sprintf("Merged %s with %d conflicting block copy(s) kept for review.", origRel, conflictCount),
			SourceKind: "notebook",
			SourceID:   origRel,
			ProfileID:  profileID,
		}, d.clock.Wall(), FactNotificationCreated)
		if err != nil {
			return err
		}
		if inserted {
			d.announceCommitted()
		}
	}
	return nil
}

func swapDocExt(rel, newExt string) string {
	ext := posixpath.Ext(rel)
	if ext != "" {
		return rel[:len(rel)-len(ext)] + newExt
	}
	return rel + newExt
}

func chooseNotebookCopyPath(nbFS *fsdoc.Store, sourcePath, requested string) (string, error) {
	if requested != "" {
		if !attndoc.IsAttnDocPath(requested) {
			requested += attndoc.FileExt
		}
		clean, err := fsdoc.CleanPath(requested)
		if err != nil {
			return "", err
		}
		if exists, err := nbFS.Exists(clean); err != nil {
			return "", err
		} else if exists {
			return "", fmt.Errorf("notebook target already exists: %s", clean)
		}
		return clean, nil
	}

	base := filepath.Base(sourcePath)
	ext := posixpath.Ext(base)
	stem := strings.TrimSuffix(base, ext)
	stem = sanitizeCopyStem(stem)
	if stem == "" {
		stem = "note"
	}
	candidate := "imported/" + stem + attndoc.FileExt
	exists, err := nbFS.Exists(candidate)
	if err != nil {
		return "", err
	}
	if !exists {
		return candidate, nil
	}
	for n := 2; ; n++ {
		cand := "imported/" + stem + "-" + strconv.Itoa(n) + attndoc.FileExt
		exists, err := nbFS.Exists(cand)
		if err != nil {
			return "", err
		}
		if !exists {
			return cand, nil
		}
	}
}

func sanitizeCopyStem(stem string) string {
	var b strings.Builder
	lastDash := false
	for _, r := range strings.ToLower(strings.TrimSpace(stem)) {
		if (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') || r == '_' {
			b.WriteRune(r)
			lastDash = false
		} else if !lastDash && b.Len() > 0 {
			b.WriteByte('-')
			lastDash = true
		}
	}
	return strings.Trim(b.String(), "-")
}
