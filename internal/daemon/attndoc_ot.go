package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

var errBlockDocConflict = errors.New("document changed on disk; reopen to resync")

type blockDocs struct {
	mu    sync.Mutex
	byKey map[string]*blockDoc
	byID  map[string]*blockDoc
}

type blockDoc struct {
	mu             sync.Mutex
	id             string
	profileID      string
	backing        docBacking
	holds          int
	members        map[string]*wsClient
	loaded         bool
	fileHash       string
	rev            int
	doc            attndoc.Doc
	stamp          string
	rawFallback    bool
	fallbackReason attndoc.FallbackReason
	repairedIDs    int
	sidecar        blockSidecarState
}

type blockSidecarState struct {
	Edits       map[string]livedoc.Edit `json:"edits,omitempty"`
	Spans       []blockAttributionSpan  `json:"spans,omitempty"`
	Threads     []blockThread           `json:"threads,omitempty"`
	Suggestions []blockSuggestion       `json:"suggestions,omitempty"`
	Collab      *livedoc.Collab         `json:"collab,omitempty"`
}

type blockAttributionSpan struct {
	BlockID string `json:"block_id"`
	Start   int    `json:"start"`
	End     int    `json:"end"`
	EditID  string `json:"edit_id"`
}

type blockThread struct {
	ID         string                  `json:"id"`
	BlockID    string                  `json:"block_id,omitempty"`
	Start      int                     `json:"start,omitempty"`
	End        int                     `json:"end,omitempty"`
	QuotedText string                  `json:"quoted_text,omitempty"`
	Kind       string                  `json:"kind"`
	Resolved   bool                    `json:"resolved,omitempty"`
	Messages   []livedoc.ThreadMessage `json:"messages"`
}

type blockSuggestion struct {
	ID        string         `json:"id"`
	BlockID   string         `json:"block_id"`
	Start     int            `json:"start"`
	End       int            `json:"end"`
	OldText   string         `json:"old_text"`
	NewText   string         `json:"new_text"`
	Note      string         `json:"note,omitempty"`
	Author    livedoc.Author `json:"author"`
	CreatedAt time.Time      `json:"created_at"`
}

func blockDocMapKey(profileID, docKey string) string {
	return profileID + "\x00" + docKey
}

func (d *Daemon) holdBlockDoc(profileID string, backing docBacking) *blockDoc {
	mapKey := blockDocMapKey(profileID, backing.Key())
	d.blockDocs.mu.Lock()
	defer d.blockDocs.mu.Unlock()
	if d.blockDocs.byKey == nil {
		d.blockDocs.byKey = map[string]*blockDoc{}
		d.blockDocs.byID = map[string]*blockDoc{}
	}
	bd := d.blockDocs.byKey[mapKey]
	if bd == nil {
		bd = &blockDoc{
			id:        "bd-" + uuid.NewString()[:12],
			profileID: profileID,
			backing:   backing,
			members:   map[string]*wsClient{},
		}
		d.blockDocs.byKey[mapKey] = bd
		d.blockDocs.byID[bd.id] = bd
	}
	bd.holds++
	return bd
}

func (d *Daemon) holdBlockDocByID(docID string) *blockDoc {
	d.blockDocs.mu.Lock()
	defer d.blockDocs.mu.Unlock()
	bd := d.blockDocs.byID[docID]
	if bd != nil {
		bd.holds++
	}
	return bd
}

func (d *Daemon) releaseBlockDoc(bd *blockDoc) {
	d.blockDocs.mu.Lock()
	defer d.blockDocs.mu.Unlock()
	bd.holds--
	bd.mu.Lock()
	defer bd.mu.Unlock()
	if bd.holds == 0 && len(bd.members) == 0 {
		delete(d.blockDocs.byID, bd.id)
		delete(d.blockDocs.byKey, blockDocMapKey(bd.profileID, bd.backing.Key()))
	}
}

func (d *Daemon) reloadBlockDocFromBackingLocked(ctx context.Context, bd *blockDoc) (wasLoaded bool, changed bool, err error) {
	content, exists, err := bd.backing.Read(ctx)
	if err != nil {
		return bd.loaded, false, err
	}
	if !exists {
		return bd.loaded, false, fmt.Errorf("%w: %s", os.ErrNotExist, bd.backing.Display())
	}
	diskHash := notebook.Hash([]byte(content))
	if bd.loaded && bd.fileHash == diskHash {
		return true, false, nil
	}
	wasLoaded = bd.loaded
	parsed := attndoc.ParseTolerant([]byte(content))
	if parsed.RawFallback {
		bd.rawFallback = true
		bd.fallbackReason = parsed.Reason
		bd.repairedIDs = 0
		bd.doc = attndoc.Doc{V: attndoc.SchemaVersion}
		bd.stamp = attndoc.StampBytes([]byte(content))
	} else {
		bd.rawFallback = false
		bd.fallbackReason = ""
		bd.repairedIDs = len(parsed.RepairedIDs)
		bd.doc = parsed.Doc
		stamp, err := attndoc.Stamp(parsed.Doc)
		if err != nil {
			return wasLoaded, false, err
		}
		bd.stamp = stamp
	}
	bd.fileHash = diskHash
	if !bd.loaded {
		if row, found, err := d.profileStore(bd.profileID).AttnDocSidecar(bd.backing.Key()); err == nil && found {
			bd.rev = row.Rev
			var sidecar blockSidecarState
			if len(row.State) > 0 && json.Unmarshal(row.State, &sidecar) == nil {
				bd.sidecar = sidecar
			}
		}
		bd.loaded = true
	}
	return wasLoaded, true, nil
}

func (d *Daemon) reloadBlockDocLocked(ctx context.Context, bd *blockDoc) error {
	var prevDoc attndoc.Doc
	var prevRawFallback bool
	var prevStamp string
	var prevSyncConflict bool
	if bd.loaded {
		prevDoc = bd.doc
		prevRawFallback = bd.rawFallback
		prevStamp = bd.stamp
		prevSyncConflict = attndoc.HasSyncConflict(bd.doc)
	}
	wasLoaded, changed, err := d.reloadBlockDocFromBackingLocked(ctx, bd)
	if err != nil || !changed || !wasLoaded {
		return err
	}
	if !prevRawFallback && !bd.rawFallback && prevSyncConflict == attndoc.HasSyncConflict(bd.doc) {
		if prevStamp == bd.stamp {
			return nil
		}
		if diffOps := attndoc.PlanDocDiff(prevDoc, bd.doc); len(diffOps) > 0 {
			nextRev := bd.rev + 1
			opID := "disk-" + uuid.NewString()[:12]
			author := livedoc.Author{Kind: livedoc.AuthorUnknown}
			edit := livedoc.Edit{
				ID:       opID,
				Author:   author,
				Activity: "File write",
				At:       d.clock.Wall().UTC(),
			}
			updateSidecarForOps(&bd.sidecar, diffOps, edit)
			opsBytes, _ := json.Marshal(diffOps)
			authorBytes, _ := json.Marshal(author)
			sidecarBytes, _ := json.Marshal(bd.sidecar)
			if err := d.profileStore(bd.profileID).AppendAttnDocSidecarOp(bd.backing.Key(), store.AttnDocSidecarOp{
				Rev:      nextRev,
				OpID:     opID,
				ClientID: liveDocDaemonClient,
				Ops:      opsBytes,
				Author:   authorBytes,
			}, sidecarBytes); err == nil {
				bd.rev = nextRev
				protoAuthor := protocolLiveDocAuthor(author)
				for clientID, member := range bd.members {
					if member.selectedProfile() != bd.profileID {
						continue
					}
					d.sendToClient(member, protocol.DocBlockOpsMessage{
						Event:       protocol.EventDocBlockOps,
						Doc:         bd.id,
						Client:      clientID,
						Rev:         nextRev,
						OpID:        opID,
						Stamp:       bd.stamp,
						OpsJson:     string(opsBytes),
						SidecarJson: protocol.Ptr(string(sidecarBytes)),
						Author:      &protoAuthor,
					})
				}
				return nil
			}
		}
	}
	bd.rev++
	sidecarBytes, _ := json.Marshal(bd.sidecar)
	_ = d.profileStore(bd.profileID).SaveAttnDocSidecar(bd.backing.Key(), bd.rev, sidecarBytes)
	for clientID, member := range bd.members {
		d.sendToClient(member, protocol.DocBlockRefusedMessage{
			Event:  protocol.EventDocBlockRefused,
			Doc:    bd.id,
			Client: clientID,
			Error:  errBlockDocConflict.Error(),
		})
	}
	return nil
}

func (d *Daemon) dropBlockDocClient(client *wsClient) {
	d.dropBlockDocsOutside(client, "")
}

func (d *Daemon) holdExistingBlockDoc(profileID, docKey string) *blockDoc {
	mapKey := blockDocMapKey(profileID, docKey)
	d.blockDocs.mu.Lock()
	defer d.blockDocs.mu.Unlock()
	bd := d.blockDocs.byKey[mapKey]
	if bd != nil {
		bd.holds++
	}
	return bd
}

func (d *Daemon) closeBlockDocMembersLocked(bd *blockDoc, reason string) {
	for cid, member := range bd.members {
		d.sendToClient(member, protocol.DocBlockRefusedMessage{
			Event:  protocol.EventDocBlockRefused,
			Doc:    bd.id,
			Client: cid,
			Error:  reason,
		})
	}
	clear(bd.members)
}

func (d *Daemon) reloadOpenBlockDocsForPath(absPath string) {
	clean := filepath.Clean(absPath)
	d.blockDocs.mu.Lock()
	var matched []*blockDoc
	for _, bd := range d.blockDocs.byID {
		if bd.backing.Host() == "" && filepath.Clean(bd.backing.Path()) == clean {
			bd.holds++
			matched = append(matched, bd)
		}
	}
	d.blockDocs.mu.Unlock()
	for _, bd := range matched {
		bd.mu.Lock()
		_ = d.reloadBlockDocLocked(d.life.Context(), bd)
		bd.mu.Unlock()
		d.releaseBlockDoc(bd)
	}
}

func (d *Daemon) dropBlockDocsOutside(client *wsClient, keepProfileID string) {
	d.blockDocs.mu.Lock()
	docs := make([]*blockDoc, 0, len(d.blockDocs.byID))
	for _, bd := range d.blockDocs.byID {
		if keepProfileID != "" && bd.profileID == keepProfileID {
			continue
		}
		bd.holds++
		docs = append(docs, bd)
	}
	d.blockDocs.mu.Unlock()

	for _, bd := range docs {
		bd.mu.Lock()
		removed := false
		for cid, c := range bd.members {
			if c == client {
				delete(bd.members, cid)
				removed = true
			}
		}
		empty := removed && len(bd.members) == 0
		bd.mu.Unlock()
		if empty {
			if sb, ok := bd.backing.(seedDocBacking); ok {
				d.closeSeedBodyCoalesce(sb.seedID)
			}
		}
		d.releaseBlockDoc(bd)
	}
}

func (d *Daemon) handleDocBlockOpen(client *wsClient, msg *protocol.DocBlockOpenMessage) {
	rawHost := strings.TrimSpace(protocol.Deref(msg.Host))
	rawPath := strings.TrimSpace(msg.Path)
	rawSeedID := strings.TrimSpace(protocol.Deref(msg.SeedID))
	if rawSeedID == "" && strings.HasPrefix(rawPath, "seed:") {
		rawSeedID = strings.TrimSpace(strings.TrimPrefix(rawPath, "seed:"))
	}
	profileID := client.selectedProfile()
	trusted := client.isTrustedAppClient()
	d.life.Go("handleDocBlockOpen", func() {
		fail := func(err error) {
			d.sendToClient(client, protocol.DocBlockSnapshotMessage{
				Event:     protocol.EventDocBlockSnapshot,
				RequestID: msg.RequestID,
				Success:   false,
				Error:     protocol.Ptr(err.Error()),
			})
		}
		var backing docBacking
		if rawSeedID != "" {
			seed, _, err := d.readSeed(rawSeedID)
			if err != nil || seed.ProfileID != profileID {
				fail(fmt.Errorf("seed %s not found", rawSeedID))
				return
			}
			backing = seedDocBacking{d: d, profileID: profileID, seedID: seed.ID, actor: who.User()}
		} else {
			if (rawHost != "" || filepath.IsAbs(rawPath)) && !trusted {
				fail(errors.New("opening a document outside the Notebook requires the authenticated attn app client"))
				return
			}
			var err error
			backing, err = d.resolveDocBacking(profileID, rawHost, rawPath, "")
			if err != nil {
				fail(err)
				return
			}
			if !attndoc.IsAttnDocPath(backing.Path()) {
				fail(fmt.Errorf("%s is not an .attndoc file", backing.Display()))
				return
			}
			if !trusted && !backing.IsNotebook() {
				fail(errors.New("opening a document outside the Notebook requires the authenticated attn app client"))
				return
			}
		}
		bd := d.holdBlockDoc(profileID, backing)
		defer d.releaseBlockDoc(bd)

		bd.mu.Lock()
		if err := d.reloadBlockDocLocked(d.life.Context(), bd); err != nil {
			bd.mu.Unlock()
			fail(err)
			return
		}
		clientID := "c-" + uuid.NewString()[:12]
		bd.members[clientID] = client
		snap := protocol.DocBlockSnapshotMessage{
			Event:     protocol.EventDocBlockSnapshot,
			RequestID: msg.RequestID,
			Success:   true,
			Doc:       protocol.Ptr(bd.id),
			Path:      protocol.Ptr(bd.backing.Display()),
			Client:    protocol.Ptr(clientID),
			Rev:       protocol.Ptr(bd.rev),
			Stamp:     protocol.Ptr(bd.stamp),
		}
		if bd.rawFallback {
			snap.RawFallback = protocol.Ptr(true)
			snap.FallbackReason = protocol.Ptr(string(bd.fallbackReason))
		} else {
			if raw, marshalErr := attndoc.MarshalCanonical(bd.doc); marshalErr == nil {
				snap.DocJson = protocol.Ptr(string(raw))
			}
			if bd.repairedIDs > 0 {
				snap.RepairedIds = protocol.Ptr(bd.repairedIDs)
			}
			if attndoc.HasSyncConflict(bd.doc) {
				snap.SyncConflict = protocol.Ptr(true)
			}
		}
		if sidecarRaw, marshalErr := json.Marshal(bd.sidecar); marshalErr == nil {
			snap.SidecarJson = protocol.Ptr(string(sidecarRaw))
		}
		if pendingID := strings.TrimSpace(protocol.Deref(msg.PendingOpID)); pendingID != "" {
			if _, found, err := d.profileStore(bd.profileID).FindAttnDocSidecarOpByID(bd.backing.Key(), pendingID); err == nil {
				snap.PendingOpApplied = protocol.Ptr(found)
			}
		}
		if msg.SinceRev != nil && *msg.SinceRev >= 0 && *msg.SinceRev < bd.rev && !bd.rawFallback {
			if rows, err := d.profileStore(bd.profileID).AttnDocSidecarOpsSince(bd.backing.Key(), *msg.SinceRev); err == nil {
				wantCount := bd.rev - *msg.SinceRev
				if len(rows) == wantCount {
					contiguous := true
					sinceOps := make([]protocol.DocBlockCommittedOp, len(rows))
					for i, row := range rows {
						if row.Rev != *msg.SinceRev+1+i {
							contiguous = false
							break
						}
						sinceOps[i] = protocol.DocBlockCommittedOp{
							Rev:     row.Rev,
							OpID:    row.OpID,
							OpsJson: string(row.Ops),
						}
					}
					if contiguous {
						snap.SinceOps = sinceOps
					}
				}
			}
		}
		bd.mu.Unlock()
		d.sendToClient(client, snap)
	})
}

func (d *Daemon) handleDocBlockClose(client *wsClient, msg *protocol.DocBlockCloseMessage) {
	bd := d.holdBlockDocByID(msg.Doc)
	if bd == nil {
		return
	}
	defer d.releaseBlockDoc(bd)
	bd.mu.Lock()
	if bd.members[msg.Client] == client {
		delete(bd.members, msg.Client)
	}
	empty := len(bd.members) == 0
	bd.mu.Unlock()
	if empty {
		if sb, ok := bd.backing.(seedDocBacking); ok {
			d.closeSeedBodyCoalesce(sb.seedID)
		}
	}
}

func (d *Daemon) handleDocBlockOp(client *wsClient, msg *protocol.DocBlockOpMessage) {
	d.life.Go("handleDocBlockOp", func() {
		refuse := func(err error) {
			d.sendToClient(client, protocol.DocBlockRefusedMessage{
				Event:  protocol.EventDocBlockRefused,
				Doc:    msg.Doc,
				Client: msg.Client,
				OpID:   protocol.Ptr(msg.OpID),
				Error:  err.Error(),
			})
		}
		bd := d.holdBlockDocByID(msg.Doc)
		if bd == nil {
			refuse(errors.New("document is not open"))
			return
		}
		defer d.releaseBlockDoc(bd)
		var clientOps []attndoc.Op
		if err := json.Unmarshal([]byte(msg.OpsJson), &clientOps); err != nil {
			refuse(fmt.Errorf("invalid ops_json: %w", err))
			return
		}

		bd.mu.Lock()
		if bd.members[msg.Client] != client || client.selectedProfile() != bd.profileID {
			bd.mu.Unlock()
			refuse(errors.New("this client has not opened the document"))
			return
		}
		if bd.rawFallback {
			bd.mu.Unlock()
			refuse(errors.New("cannot apply block ops while document is in raw fallback mode"))
			return
		}
		if existing, found, err := d.profileStore(bd.profileID).FindAttnDocSidecarOpByID(bd.backing.Key(), msg.OpID); err == nil && found {
			stamp := bd.stamp
			sidecarRaw, _ := json.Marshal(bd.sidecar)
			bd.mu.Unlock()
			d.sendToClient(client, protocol.DocBlockOpsMessage{
				Event:       protocol.EventDocBlockOps,
				Doc:         bd.id,
				Client:      msg.Client,
				Rev:         existing.Rev,
				OpID:        existing.OpID,
				Stamp:       stamp,
				OpsJson:     string(existing.Ops),
				SidecarJson: protocol.Ptr(string(sidecarRaw)),
			})
			return
		}
		if msg.BaseRev < 0 || msg.BaseRev > bd.rev {
			bd.mu.Unlock()
			refuse(fmt.Errorf("base_rev %d out of range for rev %d", msg.BaseRev, bd.rev))
			return
		}

		transformed := clientOps
		if msg.BaseRev < bd.rev {
			priorRows, err := d.profileStore(bd.profileID).AttnDocSidecarOpsSince(bd.backing.Key(), msg.BaseRev)
			if err != nil {
				bd.mu.Unlock()
				refuse(err)
				return
			}
			wantCount := bd.rev - msg.BaseRev
			if len(priorRows) != wantCount {
				bd.mu.Unlock()
				refuse(fmt.Errorf("base_rev %d is too old to transform against rev %d; reopen document to resync", msg.BaseRev, bd.rev))
				return
			}
			for i, row := range priorRows {
				wantRev := msg.BaseRev + 1 + i
				if row.Rev != wantRev {
					bd.mu.Unlock()
					refuse(fmt.Errorf("op history gap at rev %d (got %d); reopen document to resync", wantRev, row.Rev))
					return
				}
				var serverOps []attndoc.Op
				if unmarshalErr := json.Unmarshal(row.Ops, &serverOps); unmarshalErr != nil {
					bd.mu.Unlock()
					refuse(unmarshalErr)
					return
				}
				transformed = attndoc.TransformOps(transformed, serverOps, false)
			}
		}

		nextDoc, committed, err := attndoc.ApplyOps(bd.doc, transformed)
		if err != nil {
			bd.mu.Unlock()
			refuse(err)
			return
		}
		raw, err := attndoc.MarshalCanonical(nextDoc)
		if err != nil {
			bd.mu.Unlock()
			refuse(err)
			return
		}
		newHash, err := writeBlockDocToBacking(d.life.Context(), bd.backing, raw, bd.fileHash)
		if err != nil {
			bd.mu.Unlock()
			refuse(err)
			return
		}

		nextRev := bd.rev + 1
		nextStamp := attndoc.StampBytes(raw)
		updateSidecarForOps(&bd.sidecar, committed, livedoc.ByUser())
		opsBytes, _ := json.Marshal(committed)
		sidecarBytes, _ := json.Marshal(bd.sidecar)
		if err := d.profileStore(bd.profileID).AppendAttnDocSidecarOp(bd.backing.Key(), store.AttnDocSidecarOp{
			Rev:      nextRev,
			OpID:     msg.OpID,
			ClientID: msg.Client,
			Ops:      opsBytes,
		}, sidecarBytes); err != nil {
			bd.mu.Unlock()
			refuse(err)
			return
		}

		bd.doc = nextDoc
		bd.fileHash = newHash
		bd.rev = nextRev
		bd.stamp = nextStamp
		bd.repairedIDs = 0
		recipients := make(map[string]*wsClient, len(bd.members))
		for cid, c := range bd.members {
			if c.selectedProfile() == bd.profileID {
				recipients[cid] = c
			}
		}
		bd.mu.Unlock()

		for cid, c := range recipients {
			d.sendToClient(c, protocol.DocBlockOpsMessage{
				Event:       protocol.EventDocBlockOps,
				Doc:         bd.id,
				Client:      cid,
				Rev:         nextRev,
				OpID:        msg.OpID,
				Stamp:       nextStamp,
				OpsJson:     string(opsBytes),
				SidecarJson: protocol.Ptr(string(sidecarBytes)),
			})
		}
	})
}

func (d *Daemon) handleDocBlockComment(client *wsClient, msg *protocol.DocBlockCommentMessage) {
	d.life.Go("handleDocBlockComment", func() {
		fail := func(err error) {
			d.sendToClient(client, protocol.DocBlockThreadResultMessage{
				Event:     protocol.EventDocBlockThreadResult,
				RequestID: msg.RequestID,
				Ok:        false,
				Error:     protocol.Ptr(err.Error()),
			})
		}
		bd := d.holdBlockDocByID(msg.Doc)
		if bd == nil {
			fail(errors.New("document is not open"))
			return
		}
		defer d.releaseBlockDoc(bd)
		text := strings.TrimSpace(msg.Text)
		if text == "" {
			fail(errors.New("comment text is required"))
			return
		}
		kind := strings.ToLower(strings.TrimSpace(protocol.Deref(msg.Kind)))
		if kind == "" {
			kind = livedoc.ThreadKindComment
		}
		bd.mu.Lock()
		if bd.members[msg.Client] != client || client.selectedProfile() != bd.profileID {
			bd.mu.Unlock()
			fail(errors.New("this client has not opened the document"))
			return
		}
		thread := blockThread{
			ID:         "t-" + uuid.NewString()[:8],
			BlockID:    protocol.Deref(msg.BlockID),
			Start:      protocol.Deref(msg.Start),
			End:        protocol.Deref(msg.End),
			QuotedText: protocol.Deref(msg.Quote),
			Kind:       kind,
			Messages: []livedoc.ThreadMessage{{
				ID:        uuid.NewString(),
				Author:    livedoc.Author{Kind: livedoc.AuthorUser},
				Text:      text,
				CreatedAt: d.clock.Wall().UTC(),
			}},
		}
		bd.sidecar.Threads = append(bd.sidecar.Threads, thread)
		sidecarBytes, _ := json.Marshal(bd.sidecar)
		if err := d.profileStore(bd.profileID).SaveAttnDocSidecar(bd.backing.Key(), bd.rev, sidecarBytes); err != nil {
			bd.mu.Unlock()
			fail(err)
			return
		}
		bd.mu.Unlock()
		d.sendToClient(client, protocol.DocBlockThreadResultMessage{
			Event:       protocol.EventDocBlockThreadResult,
			RequestID:   msg.RequestID,
			Ok:          true,
			ThreadID:    protocol.Ptr(thread.ID),
			SidecarJson: protocol.Ptr(string(sidecarBytes)),
		})
	})
}

func (d *Daemon) handleDocBlockReply(client *wsClient, msg *protocol.DocBlockReplyMessage) {
	d.life.Go("handleDocBlockReply", func() {
		fail := func(err error) {
			d.sendToClient(client, protocol.DocBlockThreadResultMessage{
				Event:     protocol.EventDocBlockThreadResult,
				RequestID: msg.RequestID,
				Ok:        false,
				Error:     protocol.Ptr(err.Error()),
			})
		}
		bd := d.holdBlockDocByID(msg.Doc)
		if bd == nil {
			fail(errors.New("document is not open"))
			return
		}
		defer d.releaseBlockDoc(bd)
		text := strings.TrimSpace(msg.Text)
		if text == "" {
			fail(errors.New("reply text is required"))
			return
		}
		bd.mu.Lock()
		if bd.members[msg.Client] != client || client.selectedProfile() != bd.profileID {
			bd.mu.Unlock()
			fail(errors.New("this client has not opened the document"))
			return
		}
		idx := slices.IndexFunc(bd.sidecar.Threads, func(t blockThread) bool { return t.ID == msg.ThreadID })
		if idx < 0 {
			bd.mu.Unlock()
			fail(fmt.Errorf("thread %s not found", msg.ThreadID))
			return
		}
		bd.sidecar.Threads[idx].Messages = append(bd.sidecar.Threads[idx].Messages, livedoc.ThreadMessage{
			ID:        uuid.NewString(),
			Author:    livedoc.Author{Kind: livedoc.AuthorUser},
			Text:      text,
			CreatedAt: d.clock.Wall().UTC(),
		})
		if protocol.Deref(msg.Resolve) {
			bd.sidecar.Threads[idx].Resolved = true
		}
		sidecarBytes, _ := json.Marshal(bd.sidecar)
		if err := d.profileStore(bd.profileID).SaveAttnDocSidecar(bd.backing.Key(), bd.rev, sidecarBytes); err != nil {
			bd.mu.Unlock()
			fail(err)
			return
		}
		bd.mu.Unlock()
		d.sendToClient(client, protocol.DocBlockThreadResultMessage{
			Event:       protocol.EventDocBlockThreadResult,
			RequestID:   msg.RequestID,
			Ok:          true,
			ThreadID:    protocol.Ptr(msg.ThreadID),
			SidecarJson: protocol.Ptr(string(sidecarBytes)),
		})
	})
}

func writeBlockDocToBacking(ctx context.Context, backing docBacking, raw []byte, expectedBaseHash string) (string, error) {
	var writeRes docWriteResult
	var writeErr error
	backing.WithWriteLock(func() (string, bool) {
		writeRes, writeErr = backing.Write(ctx, string(raw), expectedBaseHash)
		if writeErr != nil || writeRes.conflict {
			return "", false
		}
		return writeRes.hash, true
	})
	if writeErr != nil {
		return "", writeErr
	}
	if writeRes.conflict {
		return "", errBlockDocConflict
	}
	backing.AfterWrite(string(raw), writeRes)
	backing.NotifyChanged()
	return writeRes.hash, nil
}

func offsetThroughSplice(pos int, op attndoc.Op) int {
	if op.Del > 0 && pos > op.At {
		pos = max(op.At, pos-op.Del)
	}
	if op.Ins != "" && op.At < pos {
		pos += len(op.Ins)
	}
	return pos
}

func updateSidecarForOps(sidecar *blockSidecarState, ops []attndoc.Op, edit livedoc.Edit) {
	if edit.Author.Kind != livedoc.AuthorUser && edit.ID != "" {
		if sidecar.Edits == nil {
			sidecar.Edits = map[string]livedoc.Edit{}
		}
		sidecar.Edits[edit.ID] = edit
	}
	for _, op := range ops {
		switch op.Op {
		case attndoc.OpSplice:
			for i := range sidecar.Spans {
				s := &sidecar.Spans[i]
				if s.BlockID == op.BlockID {
					s.Start, s.End = offsetThroughSplice(s.Start, op), offsetThroughSplice(s.End, op)
				}
			}
			if edit.Author.Kind != livedoc.AuthorUser && edit.ID != "" && op.Ins != "" {
				sidecar.Spans = append(sidecar.Spans, blockAttributionSpan{
					BlockID: op.BlockID,
					Start:   op.At,
					End:     op.At + len(op.Ins),
					EditID:  edit.ID,
				})
			}
			for i := range sidecar.Threads {
				t := &sidecar.Threads[i]
				if t.BlockID != op.BlockID || (t.Start == 0 && t.End == 0) {
					continue
				}
				if op.Del > 0 {
					if t.Start > op.At {
						if t.Start < op.At+op.Del {
							t.Start = op.At
						} else {
							t.Start -= op.Del
						}
					}
					if t.End > op.At {
						if t.End < op.At+op.Del {
							t.End = op.At
						} else {
							t.End -= op.Del
						}
					}
				}
				if op.Ins != "" {
					if op.At <= t.Start {
						t.Start += len(op.Ins)
					}
					if op.At < t.End {
						t.End += len(op.Ins)
					}
				}
			}
		case attndoc.OpDelete:
			for i := range sidecar.Threads {
				if sidecar.Threads[i].BlockID == op.BlockID {
					sidecar.Threads[i].BlockID = ""
					sidecar.Threads[i].Start = 0
					sidecar.Threads[i].End = 0
				}
			}
		case attndoc.OpReplace:
			if edit.Author.Kind != livedoc.AuthorUser && edit.ID != "" && op.Block != nil {
				n := len(attndoc.RunsPlainText(op.Block.C))
				sidecar.Spans = append(sidecar.Spans, blockAttributionSpan{
					BlockID: op.BlockID,
					Start:   0,
					End:     n,
					EditID:  edit.ID,
				})
			}
		}
	}
}

func affectedBlockIDs(ops []attndoc.Op) []string {
	seen := map[string]bool{}
	var ids []string
	add := func(id string) {
		if id != "" && !seen[id] {
			seen[id] = true
			ids = append(ids, id)
		}
	}
	for _, op := range ops {
		add(op.BlockID)
		if op.Block != nil {
			add(op.Block.ID)
		}
		add(op.NewID)
		add(op.TargetID)
		add(op.SourceID)
	}
	return ids
}

func (d *Daemon) resolveAttnDocCaller(c command.Caller, rawPath string) (docBacking, string, error) {
	profile, err := d.resolveGardenProfile(c.Session, c.Profile, "")
	if err != nil {
		return nil, "", err
	}
	callerHost := ""
	if sessionID := protocol.TrimID(c.Session); sessionID != "" {
		if row := d.profileStore(profile.ID).GetSession(sessionID); row != nil {
			callerHost = d.machineFor(protocol.Deref(row.Host)).Outpost()
		}
	}
	backing, err := d.resolveDocBacking(profile.ID, callerHost, rawPath, d.callerDirectory(c))
	if err != nil {
		return nil, "", err
	}
	return backing, profile.ID, nil
}

type attnDocMutationResult struct {
	hash           string
	stamp          string
	rev            int
	appliedOps     int
	affectedBlocks []string
	preview        string
}

func (d *Daemon) mutateAttnDoc(
	ctx context.Context,
	profileID string,
	backing docBacking,
	expectedStamp string,
	dryRun bool,
	author livedoc.Author,
	note string,
	plan func(attndoc.Doc) ([]attndoc.Op, error),
) (attnDocMutationResult, error) {
	bd := d.holdBlockDoc(profileID, backing)
	defer d.releaseBlockDoc(bd)

	bd.mu.Lock()
	if err := d.reloadBlockDocLocked(ctx, bd); err != nil {
		bd.mu.Unlock()
		if errors.Is(err, os.ErrNotExist) {
			return attnDocMutationResult{}, command.Refuse(command.CodeNotFound, "%s does not exist", backing.Display())
		}
		return attnDocMutationResult{}, err
	}
	if bd.rawFallback || bd.repairedIDs > 0 {
		bd.mu.Unlock()
		return attnDocMutationResult{}, command.Refuse(command.CodeInvalidPatch, "cannot edit malformed .attndoc %s", backing.Display())
	}
	if expected := strings.TrimSpace(expectedStamp); expected != "" && expected != bd.stamp {
		currentStamp := bd.stamp
		bd.mu.Unlock()
		return attnDocMutationResult{}, command.Refuse(command.CodeStaleStamp, "%s changed (stamp %s, expected %s)", backing.Display(), currentStamp, expected)
	}
	ops, err := plan(bd.doc)
	if err != nil {
		bd.mu.Unlock()
		return attnDocMutationResult{}, mapAttnDocCommandError(backing.Display(), err)
	}
	nextDoc, committed, err := attndoc.ApplyOps(bd.doc, ops)
	if err != nil {
		bd.mu.Unlock()
		return attnDocMutationResult{}, mapAttnDocCommandError(backing.Display(), err)
	}
	raw, err := attndoc.MarshalCanonical(nextDoc)
	if err != nil {
		bd.mu.Unlock()
		return attnDocMutationResult{}, err
	}
	nextStamp := attndoc.StampBytes(raw)
	affected := affectedBlockIDs(committed)
	if dryRun {
		bd.mu.Unlock()
		return attnDocMutationResult{
			stamp:          nextStamp,
			appliedOps:     len(committed),
			affectedBlocks: affected,
			preview:        attndoc.ExportMarkdown(nextDoc),
		}, nil
	}

	newHash, err := writeBlockDocToBacking(ctx, backing, raw, bd.fileHash)
	if err != nil {
		bd.mu.Unlock()
		if errors.Is(err, errBlockDocConflict) {
			return attnDocMutationResult{}, command.Refuse(command.CodeStaleStamp, "%s changed on disk; re-read and retry", backing.Display())
		}
		return attnDocMutationResult{}, err
	}

	edit := livedoc.Edit{
		ID:       "e-" + uuid.NewString()[:8],
		Author:   author,
		Activity: note,
		At:       d.clock.Wall().UTC(),
	}
	if edit.Activity == "" {
		edit.Activity = agentEditActivity
	}
	nextRev := bd.rev + 1
	opID := "cli-" + uuid.NewString()[:12]
	opsBytes, _ := json.Marshal(committed)
	authorBytes, _ := json.Marshal(author)
	updateSidecarForOps(&bd.sidecar, committed, edit)
	sidecarBytes, _ := json.Marshal(bd.sidecar)
	if err := d.profileStore(profileID).AppendAttnDocSidecarOp(backing.Key(), store.AttnDocSidecarOp{
		Rev:      nextRev,
		OpID:     opID,
		ClientID: liveDocDaemonClient,
		Ops:      opsBytes,
		Author:   authorBytes,
	}, sidecarBytes); err != nil {
		bd.mu.Unlock()
		return attnDocMutationResult{}, err
	}

	bd.doc = nextDoc
	bd.fileHash = newHash
	bd.rev = nextRev
	bd.stamp = nextStamp
	bd.repairedIDs = 0
	recipients := make(map[string]*wsClient, len(bd.members))
	for cid, c := range bd.members {
		recipients[cid] = c
	}
	docID := bd.id
	bd.mu.Unlock()

	if len(recipients) > 0 {
		protoAuthor := protocolLiveDocAuthor(author)
		for cid, c := range recipients {
			d.sendToClient(c, protocol.DocBlockOpsMessage{
				Event:       protocol.EventDocBlockOps,
				Doc:         docID,
				Client:      cid,
				Rev:         nextRev,
				OpID:        opID,
				Stamp:       nextStamp,
				OpsJson:     string(opsBytes),
				SidecarJson: protocol.Ptr(string(sidecarBytes)),
				Author:      &protoAuthor,
			})
		}
	}

	return attnDocMutationResult{
		hash:           newHash,
		stamp:          nextStamp,
		rev:            nextRev,
		appliedOps:     len(committed),
		affectedBlocks: affected,
	}, nil
}

func protocolLiveDocAuthor(a livedoc.Author) protocol.LiveDocAuthor {
	out := protocol.LiveDocAuthor{Kind: protocol.LiveDocAuthorKind(a.Kind)}
	if a.SessionID != "" {
		out.SessionID = protocol.Ptr(a.SessionID)
	}
	if a.Harness != "" {
		out.Harness = protocol.Ptr(a.Harness)
	}
	if a.Name != "" {
		out.Name = protocol.Ptr(a.Name)
	}
	return out
}

func (d *Daemon) runDocRead(ctx context.Context, c command.Caller, a command.DocReadArgs) (any, error) {
	backing, profileID, err := d.resolveAttnDocCaller(c, a.Path)
	if err != nil {
		return nil, err
	}
	content, exists, err := backing.Read(ctx)
	if err != nil {
		return nil, err
	}
	if !exists {
		return nil, command.Refuse(command.CodeNotFound, "%s does not exist", backing.Display())
	}
	if !attndoc.IsAttnDocPath(backing.Path()) {
		return protocol.DocReadResult{
			Path:    backing.Display(),
			Format:  "markdown",
			Content: content,
			Stamp:   attndoc.StampBytes([]byte(content)),
		}, nil
	}

	parsed := attndoc.ParseTolerant([]byte(content))
	if parsed.RawFallback {
		return protocol.DocReadResult{
			Path:    backing.Display(),
			Format:  "raw_attndoc",
			Content: content,
			Stamp:   attndoc.StampBytes([]byte(content)),
		}, nil
	}
	proj, err := attndoc.ProjectMarkdown(parsed.Doc, attndoc.ProjectOpts{
		Blocks:  a.Blocks,
		Section: a.Section,
	})
	if err != nil {
		if errors.Is(err, attndoc.ErrSectionNotFound) {
			return nil, command.Refuse(command.CodeSectionNotFound, "%v", err)
		}
		return nil, err
	}
	stamp, err := attndoc.Stamp(parsed.Doc)
	if err != nil {
		return nil, err
	}
	res := protocol.DocReadResult{
		Path:     backing.Display(),
		Format:   "attndoc",
		Content:  proj.Markdown,
		Stamp:    stamp,
		BlockIds: proj.BlockIDs,
	}
	if row, found, err := d.profileStore(profileID).AttnDocSidecar(backing.Key()); err == nil && found {
		res.Rev = protocol.Ptr(row.Rev)
	}
	return res, nil
}

func (d *Daemon) runAttnDocEdit(ctx context.Context, c command.Caller, a command.DocEditArgs) (any, error) {
	backing, profileID, err := d.resolveAttnDocCaller(c, a.Path)
	if err != nil {
		return nil, err
	}
	res, err := d.mutateAttnDoc(ctx, profileID, backing, a.Stamp, a.DryRun, d.sessionAuthor(c.Session), strings.TrimSpace(a.Note), func(doc attndoc.Doc) ([]attndoc.Op, error) {
		return attndoc.PlanStrReplace(doc, a.Old, protocol.Deref(a.New), attndoc.Guard{AllowDelete: a.AllowDelete})
	})
	if err != nil {
		return nil, err
	}
	if a.DryRun {
		return protocol.DocEditResult{
			Path:           backing.Display(),
			Outcome:        "dry_run",
			Stamp:          protocol.Ptr(res.stamp),
			DryRun:         protocol.Ptr(true),
			AffectedBlocks: res.affectedBlocks,
			Preview:        protocol.Ptr(res.preview),
		}, nil
	}
	d.profileStore(profileID).RecordFileActivity(store.FileActivity{
		ProfileID: profileID,
		Host:      d.machineFor(backing.Host()).ID(),
		Path:      backing.Path(),
		Source:    store.FileActivitySourceEdited,
		SessionID: c.Session,
		At:        d.clock.Wall(),
	})
	return protocol.DocEditResult{
		Path:           backing.Display(),
		Outcome:        "applied",
		Hash:           protocol.Ptr(res.hash),
		Stamp:          protocol.Ptr(res.stamp),
		AffectedBlocks: res.affectedBlocks,
	}, nil
}

func (d *Daemon) runDocPatch(ctx context.Context, c command.Caller, a command.DocPatchArgs) (any, error) {
	backing, profileID, err := d.resolveAttnDocCaller(c, a.Path)
	if err != nil {
		return nil, err
	}
	if !attndoc.IsAttnDocPath(backing.Path()) {
		return nil, command.Usage("doc patch requires an .attndoc file, got %s", backing.Display())
	}
	patches, err := decodeStrictPatchOps(a.Ops)
	if err != nil {
		return nil, err
	}
	res, err := d.mutateAttnDoc(ctx, profileID, backing, a.Stamp, a.DryRun, d.sessionAuthor(c.Session), "Doc patch", func(doc attndoc.Doc) ([]attndoc.Op, error) {
		return attndoc.PlanPatch(doc, patches, attndoc.Guard{AllowDelete: a.AllowDelete})
	})
	if err != nil {
		return nil, err
	}
	if a.DryRun {
		return protocol.DocPatchResult{
			Path:           backing.Display(),
			Stamp:          res.stamp,
			DryRun:         protocol.Ptr(true),
			AppliedOps:     res.appliedOps,
			AffectedBlocks: res.affectedBlocks,
			Preview:        protocol.Ptr(res.preview),
		}, nil
	}
	d.profileStore(profileID).RecordFileActivity(store.FileActivity{
		ProfileID: profileID,
		Host:      d.machineFor(backing.Host()).ID(),
		Path:      backing.Path(),
		Source:    store.FileActivitySourceEdited,
		SessionID: c.Session,
		At:        d.clock.Wall(),
	})
	return protocol.DocPatchResult{
		Path:           backing.Display(),
		Stamp:          res.stamp,
		Rev:            protocol.Ptr(res.rev),
		AppliedOps:     res.appliedOps,
		AffectedBlocks: res.affectedBlocks,
	}, nil
}

func mapAttnDocCommandError(display string, err error) error {
	switch {
	case errors.Is(err, attndoc.ErrPassageNotFound):
		return command.Refuse(command.CodePassageNotFound, "passage not found in %s", display)
	case errors.Is(err, attndoc.ErrPassageNotUnique):
		return command.Refuse(command.CodePassageNotUnique, "passage appears more than once in %s", display)
	case errors.Is(err, attndoc.ErrRichBlockDeleteRefused):
		return command.Refuse(command.CodeRichBlockDeleteRefused, "%v", err)
	case errors.Is(err, attndoc.ErrMoveCycle), errors.Is(err, attndoc.ErrInvalidOp):
		return command.Refuse(command.CodeInvalidPatch, "%v", err)
	default:
		return err
	}
}

func decodeStrictPatchOps(raw string) ([]attndoc.PatchOp, error) {
	var patches []attndoc.PatchOp
	opsDecoder := json.NewDecoder(strings.NewReader(raw))
	opsDecoder.DisallowUnknownFields()
	err := opsDecoder.Decode(&patches)
	if err == nil && opsDecoder.More() {
		err = errors.New("unexpected data after the ops array")
	}
	if err != nil {
		return nil, command.Refuse(command.CodeInvalidPatch, "invalid --ops JSON: %v", err)
	}
	return patches, nil
}

func (d *Daemon) hasOpenSeedBlockDoc(profileID, seedID string) bool {
	mapKey := blockDocMapKey(profileID, "attn://seed/"+seedID)
	d.blockDocs.mu.Lock()
	defer d.blockDocs.mu.Unlock()
	return d.blockDocs.byKey[mapKey] != nil
}

func (d *Daemon) syncOpenSeedBlockDoc(profileID, seedID, expectedPreHash string, ops []attndoc.Op, nextDoc attndoc.Doc, author livedoc.Author, note string) {
	mapKey := blockDocMapKey(profileID, "attn://seed/"+seedID)
	d.blockDocs.mu.Lock()
	bd := d.blockDocs.byKey[mapKey]
	if bd != nil {
		bd.holds++
	}
	d.blockDocs.mu.Unlock()
	if bd == nil {
		return
	}
	defer d.releaseBlockDoc(bd)

	raw, err := attndoc.MarshalCanonical(nextDoc)
	if err != nil {
		return
	}
	newHash := notebook.Hash(raw)
	nextStamp := attndoc.StampBytes(raw)

	sendResync := func(docID string, recipients map[string]*wsClient) {
		for cid, c := range recipients {
			d.sendToClient(c, protocol.DocBlockRefusedMessage{
				Event:  protocol.EventDocBlockRefused,
				Doc:    docID,
				Client: cid,
				Error:  "resync",
			})
		}
	}

	bd.mu.Lock()
	if bd.fileHash == newHash {
		bd.mu.Unlock()
		return
	}
	recipients := make(map[string]*wsClient, len(bd.members))
	for cid, c := range bd.members {
		if c.selectedProfile() == bd.profileID {
			recipients[cid] = c
		}
	}
	docID := bd.id

	forceResync := len(ops) == 0 || (expectedPreHash != "" && bd.fileHash != expectedPreHash)
	if forceResync {
		_, _, _ = d.reloadBlockDocFromBackingLocked(d.life.Context(), bd)
		bd.rev++
		sidecarBytes, _ := json.Marshal(bd.sidecar)
		_ = d.profileStore(profileID).SaveAttnDocSidecar(bd.backing.Key(), bd.rev, sidecarBytes)
		bd.mu.Unlock()
		sendResync(docID, recipients)
		return
	}

	nextRev := bd.rev + 1
	opID := "cli-" + uuid.NewString()[:12]
	opsBytes, _ := json.Marshal(ops)
	authorBytes, _ := json.Marshal(author)
	edit := livedoc.Edit{
		ID:       opID,
		Author:   author,
		Activity: note,
		At:       d.clock.Wall().UTC(),
	}
	if edit.Activity == "" {
		edit.Activity = agentEditActivity
	}
	updateSidecarForOps(&bd.sidecar, ops, edit)
	sidecarBytes, _ := json.Marshal(bd.sidecar)
	if err := d.profileStore(profileID).AppendAttnDocSidecarOp(bd.backing.Key(), store.AttnDocSidecarOp{
		Rev:      nextRev,
		OpID:     opID,
		ClientID: liveDocDaemonClient,
		Ops:      opsBytes,
		Author:   authorBytes,
	}, sidecarBytes); err != nil {
		_, _, _ = d.reloadBlockDocFromBackingLocked(d.life.Context(), bd)
		bd.rev++
		_ = d.profileStore(profileID).SaveAttnDocSidecar(bd.backing.Key(), bd.rev, sidecarBytes)
		bd.mu.Unlock()
		sendResync(docID, recipients)
		return
	}
	bd.doc = nextDoc
	bd.fileHash = newHash
	bd.rev = nextRev
	bd.stamp = nextStamp
	bd.repairedIDs = 0
	bd.mu.Unlock()

	if len(recipients) > 0 {
		protoAuthor := protocolLiveDocAuthor(author)
		for cid, c := range recipients {
			d.sendToClient(c, protocol.DocBlockOpsMessage{
				Event:       protocol.EventDocBlockOps,
				Doc:         docID,
				Client:      cid,
				Rev:         nextRev,
				OpID:        opID,
				Stamp:       nextStamp,
				OpsJson:     string(opsBytes),
				SidecarJson: protocol.Ptr(string(sidecarBytes)),
				Author:      &protoAuthor,
			})
		}
	}
}
