package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	posixpath "path"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"

	"golang.org/x/text/unicode/norm"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/syncthing/lib/attnsync"
)

func (d *Daemon) handleDocConvert(client *wsClient, msg *protocol.DocConvertMessage) {
	profileID := d.profileForClient(client)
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

		switch target {
		case protocol.DocConvertTargetMarkdown:
			newDisplay, err := d.convertAttnDocToMarkdown(d.life.Context(), profileID, local)
			if err != nil {
				fail(err)
				return
			}
			d.sendToClient(client, protocol.DocConvertResultMessage{
				Event:     protocol.EventDocConvertResult,
				RequestID: msg.RequestID,
				Success:   true,
				Path:      protocol.Ptr(newDisplay),
			})

		case protocol.DocConvertTargetAttndoc:
			newDisplay, restored, err := d.convertMarkdownToAttnDoc(d.life.Context(), profileID, local)
			if err != nil {
				fail(err)
				return
			}
			d.sendToClient(client, protocol.DocConvertResultMessage{
				Event:           protocol.EventDocConvertResult,
				RequestID:       msg.RequestID,
				Success:         true,
				Path:            protocol.Ptr(newDisplay),
				RestoredFromLru: protocol.Ptr(restored),
			})

		default:
			fail(fmt.Errorf("unsupported conversion target %q", target))
		}
	})
}

func (d *Daemon) convertAttnDocToMarkdown(ctx context.Context, profileID string, src localDocBacking) (string, error) {
	if !attndoc.IsAttnDocPath(src.rel) {
		return "", fmt.Errorf("%s is not an .attndoc file", src.Display())
	}
	targetRel := swapDocExt(src.rel, ".md")
	targetBacking := src.Move(targetRel).(localDocBacking)
	fsStore := src.fs()

	if exists, err := fsStore.Exists(targetRel); err != nil {
		return "", err
	} else if exists {
		return "", fmt.Errorf("target file already exists: %s", targetBacking.Display())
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
		return "", err
	}
	if !exists {
		return "", fmt.Errorf("%s not found", src.Display())
	}
	srcHash := notebook.Hash([]byte(raw))

	parsed := attndoc.ParseTolerant([]byte(raw))
	if parsed.RawFallback {
		return "", fmt.Errorf("cannot convert %s while it has parse or conflict errors (%s)", src.Display(), parsed.Reason)
	}
	docJSON, err := attndoc.MarshalCanonical(parsed.Doc)
	if err != nil {
		return "", fmt.Errorf("marshal attn doc: %w", err)
	}
	exportedMD := attndoc.ExportMarkdown(parsed.Doc)
	mdSHA := notebook.Hash([]byte(exportedMD))
	canonicalKey := conversionLRUKey(src)

	if err := d.store.SaveAttnDocConversionLRU(store.AttnDocConversionLRUEntry{
		ProfileID:        profileID,
		CanonicalPath:    canonicalKey,
		ExportedMDSHA256: mdSHA,
		DocJSON:          docJSON,
		ExportedMD:       exportedMD,
		UpdatedAt:        d.clock.Now().UTC(),
	}); err != nil {
		return "", fmt.Errorf("save conversion snapshot before converting: %w", err)
	}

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
		return "", writeErr
	}

	_ = d.store.DeleteAttnDocSidecar(profileID, src.Key())
	if src.IsNotebook() {
		_ = d.store.DeleteAttnDocLinkedCopy(profileID, src.Display())
	}
	if bd != nil {
		d.closeBlockDocMembersLocked(bd, "document was converted")
	}
	d.broadcastFsChanged(src.root, originUI, src.rel, targetRel)
	return targetBacking.Display(), nil
}

func (d *Daemon) convertMarkdownToAttnDoc(ctx context.Context, profileID string, src localDocBacking) (string, bool, error) {
	if !strings.EqualFold(posixpath.Ext(src.rel), ".md") {
		return "", false, fmt.Errorf("%s is not a .md file", src.Display())
	}
	targetRel := swapDocExt(src.rel, attndoc.FileExt)
	targetBacking := src.Move(targetRel).(localDocBacking)
	fsStore := src.fs()

	if exists, err := fsStore.Exists(targetRel); err != nil {
		return "", false, err
	} else if exists {
		return "", false, fmt.Errorf("target file already exists: %s", targetBacking.Display())
	}

	restored := false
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

		var docJSON []byte
		docJSON, restored, err = d.exactAttnDoc(profileID, src, raw)
		if err != nil {
			return err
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
		return "", false, err
	}

	d.broadcastFsChanged(src.root, originUI, src.rel, targetRel)
	return targetBacking.Display(), restored, nil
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

func (d *Daemon) exactAttnDoc(profileID string, src localDocBacking, md string) ([]byte, bool, error) {
	entry, found, err := d.store.LookupAttnDocConversionLRU(profileID, conversionLRUKey(src), notebook.Hash([]byte(md)), d.clock.Now().UTC())
	if err != nil {
		return nil, false, fmt.Errorf("cannot convert %s: read the layout saved for it: %w", src.Display(), err)
	}
	if found {
		if parsed := attndoc.ParseTolerant(entry.DocJSON); !parsed.RawFallback {
			restored := attndoc.RestoreFromSnapshot(md, parsed.Doc, entry.ExportedMD)
			if attndoc.LosesNestedContainer(parsed.Doc, restored) {
				return nil, false, fmt.Errorf("cannot convert %s: its attn doc had a toggle or columns inside another block, which this edit would flatten. Undo the edit, or rename the file to convert it as a plain note", src.Display())
			}
			docJSON, exported, err := marshalAndExport(restored)
			if err != nil || exported == md {
				return docJSON, err == nil, err
			}
			if attndoc.HoldsMoreThanMarkdown(restored, md) {
				return nil, false, fmt.Errorf("cannot convert %s without losing its attn doc layout: line %d is not how attn writes Markdown. Make the line match (\"- \" bullets, each paragraph on one line), or rename the file to convert it as a plain note", src.Display(), firstDifferingLine(md, exported))
			}
		}
	}
	docJSON, exported, err := marshalAndExport(attndoc.ImportMarkdownKeepingSource(md))
	if err != nil {
		return nil, false, err
	}
	if exported != md {
		return nil, false, fmt.Errorf("cannot convert %s without changing its text (first difference at line %d)", src.Display(), firstDifferingLine(md, exported))
	}
	return docJSON, false, nil
}

func marshalAndExport(doc attndoc.Doc) ([]byte, string, error) {
	docJSON, err := attndoc.MarshalCanonical(doc)
	if err != nil {
		return nil, "", fmt.Errorf("marshal attn doc: %w", err)
	}
	return docJSON, attndoc.ExportMarkdown(attndoc.ParseTolerant(docJSON).Doc), nil
}

func firstDifferingLine(a, b string) int {
	aLines, bLines := strings.Split(a, "\n"), strings.Split(b, "\n")
	i := 0
	for i < len(aLines) && i < len(bLines) && aLines[i] == bLines[i] {
		i++
	}
	return i + 1
}

func (d *Daemon) handleDocCopyToNotebook(client *wsClient, msg *protocol.DocCopyToNotebookMessage) {
	profileID := d.profileForClient(client)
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

		srcBytes := []byte(content)
		baseSHA := notebook.Hash(srcBytes)
		doc, slices := attndoc.ImportMarkdownWithSlices(srcBytes)
		docJSON, err := attndoc.MarshalCanonical(doc)
		if err != nil {
			fail(fmt.Errorf("marshal attn doc: %w", err))
			return
		}
		slicesJSON, err := json.Marshal(slices)
		if err != nil {
			fail(fmt.Errorf("marshal source slices: %w", err))
			return
		}

		nbRoot, err := d.notebookRoot(profileID)
		if err != nil {
			fail(err)
			return
		}
		nbFS := d.fsStore(nbRoot)
		notebookRel, err := chooseLinkedCopyPath(nbFS, sourceBacking.Path(), requestedDest)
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

		if err := d.store.SaveAttnDocLinkedCopy(store.AttnDocLinkedCopy{
			ProfileID:         profileID,
			NotebookPath:      notebookRel,
			SourceMachinePath: sourceBacking.Path(),
			SourceHost:        sourceBacking.Host(),
			BaseSHA256:        baseSHA,
			BaseContent:       content,
			SlicesJSON:        slicesJSON,
		}); err != nil {
			_ = os.Remove(filepath.Join(nbRoot, filepath.FromSlash(notebookRel)))
			fail(fmt.Errorf("save linked copy provenance: %w", err))
			return
		}

		d.broadcastFsChanged(nbRoot, originUI, notebookRel)
		res := protocol.DocCopyToNotebookResultMessage{
			Event:        protocol.EventDocCopyToNotebookResult,
			RequestID:    msg.RequestID,
			Success:      true,
			NotebookPath: protocol.Ptr(notebookRel),
			SourcePath:   protocol.Ptr(sourceBacking.Path()),
		}
		if sourceBacking.Host() != "" {
			res.SourceHost = protocol.Ptr(sourceBacking.Host())
		}
		d.sendToClient(client, res)
	})
}

func (d *Daemon) handleDocCopyBack(client *wsClient, msg *protocol.DocCopyBackMessage) {
	profileID := d.profileForClient(client)
	trusted := client.isTrustedAppClient()
	rawNBPath := strings.TrimSpace(msg.NotebookPath)
	confirmFull := protocol.Deref(msg.ConfirmFullExport)

	d.life.Go("handleDocCopyBack", func() {
		fail := func(err error) {
			d.sendToClient(client, protocol.DocCopyBackResultMessage{
				Event:     protocol.EventDocCopyBackResult,
				RequestID: msg.RequestID,
				Success:   false,
				Error:     protocol.Ptr(err.Error()),
			})
		}

		if !trusted {
			fail(errors.New("copying back to a repository file requires the authenticated attn app client"))
			return
		}
		notebookRel, err := fsdoc.CleanPath(rawNBPath)
		if err != nil {
			fail(err)
			return
		}
		prov, found, err := d.store.AttnDocLinkedCopy(profileID, notebookRel)
		if err != nil {
			fail(err)
			return
		}
		if !found {
			fail(fmt.Errorf("%s is not a linked copy", notebookRel))
			return
		}

		nbRoot, err := d.notebookRoot(profileID)
		if err != nil {
			fail(err)
			return
		}
		nbBacking := d.notebookDocBacking(nbRoot, notebookRel)
		ctx := d.life.Context()
		rawDoc, exists, err := nbBacking.Read(ctx)
		if err != nil {
			fail(err)
			return
		}
		if !exists {
			fail(fmt.Errorf("%s not found", notebookRel))
			return
		}

		parsed := attndoc.ParseTolerant([]byte(rawDoc))
		if parsed.RawFallback {
			fail(fmt.Errorf("cannot copy back %s while it has parse or conflict errors (%s)", notebookRel, parsed.Reason))
			return
		}

		sourceBacking, err := d.resolveDocBacking(profileID, prov.SourceHost, prov.SourceMachinePath, "")
		if err != nil {
			fail(err)
			return
		}
		d.withOpenLiveDocBacking(sourceBacking, func(ld *liveDoc) {
			ld.writeOutNow()
		})
		curRepoContent, _, readErr := sourceBacking.Read(ctx)
		if readErr != nil {
			fail(readErr)
			return
		}

		var storedSlices []attndoc.SourceSlice
		_ = json.Unmarshal(prov.SlicesJSON, &storedSlices)
		hasValidSlices := prov.BaseContent != "" && attndoc.SlicesValid([]byte(prov.BaseContent), storedSlices)

		var (
			mdBytes    []byte
			nextSlices []attndoc.SourceSlice
		)
		if !hasValidSlices {
			mdBytes, nextSlices, err = attndoc.ExportWithSlices(parsed.Doc, nil, nil)
			if err != nil {
				fail(err)
				return
			}
			if !confirmFull {
				diff := attndoc.UnifiedDiff(curRepoContent, string(mdBytes), filepath.Base(prov.SourceMachinePath))
				res := protocol.DocCopyBackResultMessage{
					Event:             protocol.EventDocCopyBackResult,
					RequestID:         msg.RequestID,
					Success:           false,
					SourcePath:        protocol.Ptr(prov.SourceMachinePath),
					NeedsConfirmation: protocol.Ptr(true),
					Diff:              protocol.Ptr(diff),
					Error:             protocol.Ptr("source slices are missing; confirm full Markdown export to overwrite"),
				}
				if prov.SourceHost != "" {
					res.SourceHost = protocol.Ptr(prov.SourceHost)
				}
				d.sendToClient(client, res)
				return
			}
		} else {
			mdBytes, nextSlices, err = attndoc.ExportWithSlices(parsed.Doc, []byte(prov.BaseContent), storedSlices)
			if err != nil {
				fail(fmt.Errorf("cannot copy back %s: %w", notebookRel, err))
				return
			}
		}

		mdText := string(mdBytes)
		var (
			writeRes docWriteResult
			writeErr error
		)
		sourceBacking.WithWriteLock(func() (string, bool) {
			writeRes, writeErr = sourceBacking.Write(ctx, mdText, prov.BaseSHA256)
			if writeErr != nil || writeRes.conflict {
				return "", false
			}
			return writeRes.hash, true
		})
		if writeErr != nil {
			fail(writeErr)
			return
		}
		if writeRes.conflict {
			freshRepo, _, _ := sourceBacking.Read(ctx)
			diff := attndoc.UnifiedDiff(freshRepo, mdText, filepath.Base(prov.SourceMachinePath))
			res := protocol.DocCopyBackResultMessage{
				Event:      protocol.EventDocCopyBackResult,
				RequestID:  msg.RequestID,
				Success:    false,
				SourcePath: protocol.Ptr(prov.SourceMachinePath),
				Conflict:   protocol.Ptr(true),
				Diff:       protocol.Ptr(diff),
				Error:      protocol.Ptr("source Markdown file changed since copy; copy-back refused"),
			}
			if prov.SourceHost != "" {
				res.SourceHost = protocol.Ptr(prov.SourceHost)
			}
			d.sendToClient(client, res)
			return
		}

		sourceBacking.AfterWrite(mdText, writeRes)
		d.withOpenLiveDocBacking(sourceBacking, func(ld *liveDoc) {
			_ = ld.reconcile(mdText)
		})
		sourceBacking.NotifyChanged()

		nextSlicesJSON, err := json.Marshal(nextSlices)
		if err != nil {
			fail(err)
			return
		}
		prov.BaseSHA256 = writeRes.hash
		prov.BaseContent = mdText
		prov.SlicesJSON = nextSlicesJSON
		if err := d.store.SaveAttnDocLinkedCopy(prov); err != nil {
			fail(fmt.Errorf("advance linked copy provenance: %w", err))
			return
		}

		res := protocol.DocCopyBackResultMessage{
			Event:      protocol.EventDocCopyBackResult,
			RequestID:  msg.RequestID,
			Success:    true,
			SourcePath: protocol.Ptr(prov.SourceMachinePath),
			BaseSHA256: protocol.Ptr(writeRes.hash),
		}
		if prov.SourceHost != "" {
			res.SourceHost = protocol.Ptr(prov.SourceHost)
		}
		d.sendToClient(client, res)
	})
}

func (d *Daemon) handleDocExportMarkdown(client *wsClient, msg *protocol.DocExportMarkdownMessage) {
	profileID := d.profileForClient(client)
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
		}, time.Now(), FactNotificationCreated)
		if err != nil {
			return err
		}
		if inserted {
			d.announceCommitted()
		}
	}
	return nil
}

func conversionLRUKey(src localDocBacking) string {
	raw := src.Display()
	ext := posixpath.Ext(raw)
	if strings.EqualFold(ext, ".md") || strings.EqualFold(ext, attndoc.FileExt) {
		raw = raw[:len(raw)-len(ext)]
	}
	if src.IsNotebook() {
		return posixpath.Clean(raw)
	}
	return filepath.Clean(raw)
}

func swapDocExt(rel, newExt string) string {
	ext := posixpath.Ext(rel)
	if ext != "" {
		return rel[:len(rel)-len(ext)] + newExt
	}
	return rel + newExt
}

func chooseLinkedCopyPath(nbFS *fsdoc.Store, sourcePath, requested string) (string, error) {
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
	stem = sanitizeLinkedStem(stem)
	if stem == "" {
		stem = "note"
	}
	candidate := "linked/" + stem + attndoc.FileExt
	exists, err := nbFS.Exists(candidate)
	if err != nil {
		return "", err
	}
	if !exists {
		return candidate, nil
	}
	for n := 2; ; n++ {
		cand := "linked/" + stem + "-" + strconv.Itoa(n) + attndoc.FileExt
		exists, err := nbFS.Exists(cand)
		if err != nil {
			return "", err
		}
		if !exists {
			return cand, nil
		}
	}
}

func sanitizeLinkedStem(stem string) string {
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
