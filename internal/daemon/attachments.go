package daemon

import (
	"bytes"
	"encoding/base64"
	"errors"
	"fmt"
	"image/png"
	"io"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

func requireCanonicalUUID(id string) error {
	parsed, err := uuid.Parse(id)
	if err != nil || parsed.String() != id {
		return fmt.Errorf("quick capture and attachment IDs must be canonical UUIDs: %q", id)
	}
	return nil
}

func (d *Daemon) attachmentPaths(a store.StoredAttachment) (string, string) {
	switch a.Owner.Kind {
	case protocol.AttachmentOwnerKindQuickCapture:
		root := filepath.Join(d.dataRoot, "quick-captures", a.ProfileID)
		return filepath.Join(root, ".staging", a.Owner.ID, a.Attachment.ID+".part"), filepath.Join(root, a.Owner.ID, a.Attachment.ID)
	case protocol.AttachmentOwnerKindModule:
		stage, _ := d.attachmentStorePaths(a.ProfileID, a.Attachment.ID)
		return stage, filepath.Join(d.home.modules.FilesFolder(a.ProfileID, a.Owner.ID), filepath.FromSlash(modules.PastedPicture(a.Attachment.ID)))
	}
	return d.attachmentStorePaths(a.ProfileID, a.Attachment.ID)
}

// pastedKept is how long a picture pasted into a module's field stays in its files folder.
const pastedKept = 24 * time.Hour

// forgetOldPastes removes the module's pasted pictures older than pastedKept, and their rows, as the
// module's next paste arrives. A picture's age is its file's, set from the home's clock when it landed.
func (d *Daemon) forgetOldPastes(profileID string, owner protocol.AttachmentOwner, arriving string) error {
	pasted, err := d.profileStore(profileID).AttachmentsOwnedBy(owner)
	if err != nil {
		return err
	}
	oldest := d.clock.Now().Add(-pastedKept)
	for _, a := range pasted {
		if a.Attachment.ID == arriving {
			continue
		}
		stage, final := d.attachmentPaths(a)
		info, err := os.Stat(final)
		if os.IsNotExist(err) {
			info, err = os.Stat(stage)
		}
		if err != nil && !os.IsNotExist(err) {
			return err
		}
		if info != nil && info.ModTime().After(oldest) {
			continue
		}
		if err := d.removeAttachmentFiles(a); err != nil {
			return err
		}
		if err := d.store.ForgetAttachment(a.Attachment.ID); err != nil {
			return err
		}
	}
	return nil
}

// forgetPastes removes every picture pasted for the owner, and their rows.
func (d *Daemon) forgetPastes(profileID string, owner protocol.AttachmentOwner) error {
	d.home.attachmentMu.Lock()
	defer d.home.attachmentMu.Unlock()
	pasted, err := d.profileStore(profileID).AttachmentsOwnedBy(owner)
	if err != nil {
		return err
	}
	for _, a := range pasted {
		if err := d.removeAttachmentFiles(a); err != nil {
			return err
		}
		if err := d.store.ForgetAttachment(a.Attachment.ID); err != nil {
			return err
		}
	}
	return nil
}

func (d *Daemon) pastedInto(session *protocol.Session) protocol.AttachmentOwner {
	kind := protocol.AttachmentOwnerKindTerminal
	if d.chat(session) {
		kind = protocol.AttachmentOwnerKindChat
	}
	return protocol.AttachmentOwner{Kind: kind, ID: string(session.ID)}
}

func (d *Daemon) forgetSessionPictures(closed *protocol.Session) {
	if closed == nil {
		return
	}
	if err := d.forgetPastes(closed.ProfileID, d.pastedInto(closed)); err != nil {
		d.logf("attachments: removing the pictures pasted into the closed session %s: %v", closed.ID, err)
	}
}

func (d *Daemon) attachmentStorePaths(profileID, id string) (string, string) {
	root := filepath.Join(d.dataRoot, "attachments", profileID)
	return filepath.Join(root, ".staging", id+".part"), filepath.Join(root, id)
}

func syncDir(path string) error {
	dir, err := os.Open(path)
	if err != nil {
		return err
	}
	defer dir.Close()
	return dir.Sync()
}

func syncParents(path, root string) error {
	for {
		if err := syncDir(path); err != nil {
			return err
		}
		if path == root {
			return nil
		}
		path = filepath.Dir(path)
	}
}

func attachmentFile(path, name string) (string, int, error) {
	f, err := os.Open(path)
	if err != nil {
		return "", 0, err
	}
	defer f.Close()
	stat, err := f.Stat()
	if err != nil {
		return "", 0, err
	}
	var head [512]byte
	n, err := f.Read(head[:])
	if err != nil && err != io.EOF {
		return "", 0, err
	}
	media := http.DetectContentType(head[:n])
	if media == "application/octet-stream" {
		if extension := mime.TypeByExtension(filepath.Ext(name)); extension != "" {
			media = extension
		}
	}
	return media, int(stat.Size()), nil
}

func (d *Daemon) checkAttachmentOwner(profileID string, owner protocol.AttachmentOwner) error {
	switch owner.Kind {
	case protocol.AttachmentOwnerKindQuickCapture:
		if err := requireCanonicalUUID(owner.ID); err != nil {
			return err
		}
		if _, err := d.profileStore(profileID).QuickCapture(owner.ID); err == nil {
			return fmt.Errorf("quick capture %s is already saved", owner.ID)
		}
		return nil
	case protocol.AttachmentOwnerKindAsk, protocol.AttachmentOwnerKindAskRun:
		stored, err := d.profileStore(profileID).GetOpenAsk(owner.ID)
		if errors.Is(err, store.ErrAskNotOpen) || profiles.CodeOf(err) == profiles.CodeCrossProfile {
			return errAskGone
		}
		if err != nil {
			return err
		}
		shown, err := d.readAsk(stored)
		if err != nil {
			return err
		}
		if !askShownIn(profileID, shown.profileID) {
			return errAskGone
		}
		return nil
	case protocol.AttachmentOwnerKindModule:
		if !d.on(setting.ModulesEnabled) {
			return fmt.Errorf("a picture pasted into a module needs the setting %s on", setting.ModulesEnabled.Key)
		}
		if _, err := d.home.modules.Running(profileID, owner.ID); err != nil {
			return err
		}
		return nil
	case protocol.AttachmentOwnerKindChat:
		if session := d.profileStore(profileID).GetSession(protocol.SessionID(owner.ID)); !d.chat(session) {
			return harness.NoChat(protocol.SessionID(owner.ID))
		}
		return nil
	case protocol.AttachmentOwnerKindTerminal:
		session := d.profileStore(profileID).GetSession(protocol.SessionID(owner.ID))
		if session == nil || d.chat(session) {
			return fmt.Errorf("no terminal of session %s takes a picture", owner.ID)
		}
		return nil
	}
	return fmt.Errorf("unknown attachment owner kind %q", owner.Kind)
}

func (d *Daemon) attachmentPut(profileID string, msg *protocol.AttachmentPutMessage) (*protocol.AttachmentPutResult, error) {
	if err := requireCanonicalUUID(msg.AttachmentID); err != nil {
		return nil, err
	}
	if msg.Offset < 0 {
		return nil, fmt.Errorf("offset must be nonnegative, asked for %d", msg.Offset)
	}
	data, err := base64.StdEncoding.DecodeString(msg.DataBase64)
	if err != nil {
		return nil, fmt.Errorf("invalid file base64: %w", err)
	}
	d.home.attachmentMu.Lock()
	defer d.home.attachmentMu.Unlock()
	a, err := d.profileStore(profileID).Attachment(msg.AttachmentID)
	if err != nil {
		return nil, err
	}
	pausepoint.At(pausepoint.AttachmentRowRead)
	if a == nil {
		if msg.Offset != 0 {
			return nil, fmt.Errorf("next_offset=0, asked for %d", msg.Offset)
		}
		if err := d.checkAttachmentOwner(profileID, msg.Owner); err != nil {
			return nil, err
		}
		pausepoint.At(pausepoint.AttachmentOwnerChecked)
		a = &store.StoredAttachment{ProfileID: profileID, Owner: msg.Owner, Attachment: protocol.Attachment{ID: msg.AttachmentID, Name: msg.Name}, State: store.AttachmentStaged}
		if err := d.saveUploadedAttachment(*a); err != nil {
			return nil, err
		}
		if msg.Owner.Kind == protocol.AttachmentOwnerKindModule {
			if err := d.forgetOldPastes(profileID, msg.Owner, msg.AttachmentID); err != nil {
				d.logf("attachments: removing old pictures pasted into module %s: %v", msg.Owner.ID, err)
			}
		}
	}
	if a.ProfileID != profileID || !uploadedFor(*a, msg.Owner) {
		return nil, fmt.Errorf("attachment %s belongs to another owner", msg.AttachmentID)
	}
	if a.Attachment.Name != msg.Name {
		return nil, fmt.Errorf("attachment %s already has a different name", msg.AttachmentID)
	}
	if a.State == store.AttachmentDiscarded {
		return nil, fmt.Errorf("attachment %s was discarded; upload with a new identity", msg.AttachmentID)
	}
	stage, final := d.attachmentPaths(*a)
	if a.State == store.AttachmentStaged {
		if _, err := os.Stat(final); err == nil {
			media, size, err := attachmentFile(final, a.Attachment.Name)
			if err != nil {
				return nil, err
			}
			if size != a.Attachment.Bytes {
				return nil, fmt.Errorf("finalized attachment byte receipt mismatch")
			}
			if err := syncDir(filepath.Dir(final)); err != nil {
				return nil, err
			}
			a.Attachment.MediaType = media
			a.State = store.AttachmentReady
			if err := d.saveUploadedAttachment(*a); err != nil {
				return nil, err
			}
		} else if !os.IsNotExist(err) {
			return nil, err
		}
	}
	path := stage
	immutable := a.State == store.AttachmentReady || a.State == store.AttachmentCommitted
	if immutable {
		path = final
	}
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		return nil, err
	}
	flags := os.O_RDWR | os.O_CREATE
	if immutable {
		flags = os.O_RDONLY
	}
	f, err := os.OpenFile(path, flags, 0600)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return nil, err
	}
	size := int(info.Size())
	if msg.Offset > size {
		return nil, fmt.Errorf("next_offset=%d, asked for %d", size, msg.Offset)
	}
	replayed, coming := data, []byte(nil)
	if held := size - msg.Offset; len(data) > held {
		replayed, coming = data[:held], data[held:]
	}
	prior := make([]byte, len(replayed))
	if _, err := f.ReadAt(prior, int64(msg.Offset)); err != nil {
		return nil, err
	}
	if !bytes.Equal(replayed, prior) || immutable && len(coming) > 0 {
		return nil, fmt.Errorf("attachment %s conflicting bytes at offset %d", msg.AttachmentID, msg.Offset)
	}
	if len(coming) > 0 {
		if _, err := f.WriteAt(coming, int64(size)); err != nil {
			return nil, err
		}
		size += len(coming)
	}
	if immutable {
		return &protocol.AttachmentPutResult{NextOffset: size, Attachment: &a.Attachment}, nil
	}
	a.Attachment.Bytes = size
	if err := d.saveUploadedAttachment(*a); err != nil {
		return nil, err
	}
	if !msg.Final {
		return &protocol.AttachmentPutResult{NextOffset: size}, nil
	}
	if msg.Offset+len(data) != size {
		return nil, fmt.Errorf("final chunk ends at %d, next_offset=%d", msg.Offset+len(data), size)
	}
	if err := f.Sync(); err != nil {
		return nil, err
	}
	if err := syncParents(filepath.Dir(stage), d.dataRoot); err != nil {
		return nil, err
	}
	media, size, err := attachmentFile(stage, a.Attachment.Name)
	if err != nil {
		return nil, err
	}
	if err := os.MkdirAll(filepath.Dir(final), 0700); err != nil {
		return nil, err
	}
	if err := os.Rename(stage, final); err != nil {
		return nil, err
	}
	if a.Owner.Kind == protocol.AttachmentOwnerKindModule {
		landed := d.clock.Now()
		if err := os.Chtimes(final, landed, landed); err != nil {
			return nil, err
		}
	}
	if err := syncDir(filepath.Dir(final)); err != nil {
		return nil, err
	}
	if err := syncDir(filepath.Dir(stage)); err != nil {
		return nil, err
	}
	crashpoint.At("quick-capture-attachment-installed")
	a.Attachment.MediaType = media
	a.Attachment.Bytes = size
	a.State = store.AttachmentReady
	if err := d.saveUploadedAttachment(*a); err != nil {
		return nil, err
	}
	return &protocol.AttachmentPutResult{NextOffset: size, Attachment: &a.Attachment}, nil
}

// uploadedFor says whether owner may name a. A profile writes one Quick Capture at a time, and what is written
// can become another capture, so a file belongs to whichever capture names it until one is sent with it.
func uploadedFor(a store.StoredAttachment, owner protocol.AttachmentOwner) bool {
	return a.Owner == owner || a.State != store.AttachmentCommitted && a.Owner.Kind == protocol.AttachmentOwnerKindQuickCapture && owner.Kind == a.Owner.Kind
}

func (d *Daemon) giveFilesToCapture(profileID, captureID string, ids []string) error {
	owner := protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindQuickCapture, ID: captureID}
	ps := d.profileStore(profileID)
	for _, id := range ids {
		a, err := ps.Attachment(id)
		if err != nil {
			return err
		}
		if a == nil || a.State != store.AttachmentReady || a.Owner == owner || !uploadedFor(*a, owner) {
			continue
		}
		_, from := d.attachmentPaths(*a)
		a.Owner = owner
		_, to := d.attachmentPaths(*a)
		if err := os.MkdirAll(filepath.Dir(to), 0700); err != nil {
			return err
		}
		if err := os.Link(from, to); err != nil && !os.IsExist(err) {
			return err
		}
		if err := syncDir(filepath.Dir(to)); err != nil {
			return err
		}
		if err := ps.GiveAttachment(id, owner); err != nil {
			return err
		}
		if err := os.Remove(from); err != nil {
			d.logf("attachments: %s now belongs to quick capture %s, and its earlier name stays: %v", id, captureID, err)
		}
	}
	return nil
}

func (d *Daemon) saveUploadedAttachment(a store.StoredAttachment) error {
	err := d.profileStore(a.ProfileID).SaveAttachment(a)
	if !errors.Is(err, store.ErrAttachmentNotSaved) {
		return err
	}
	if err := d.removeAttachmentFiles(a); err != nil {
		d.logf("attachments: removing the bytes of the refused upload %s: %v", a.Attachment.ID, err)
	}
	return errAskGone
}

func (d *Daemon) finalizedAttachment(profileID, id string) (store.StoredAttachment, error) {
	a, err := d.profileStore(profileID).Attachment(id)
	if err != nil && profiles.CodeOf(err) != profiles.CodeCrossProfile {
		return store.StoredAttachment{}, err
	}
	if a == nil || (a.State != store.AttachmentReady && a.State != store.AttachmentCommitted) {
		return store.StoredAttachment{}, fmt.Errorf("attachment %s is not finalized", id)
	}
	return *a, nil
}

const attachmentChunkBytes = 32 * 1024

func (d *Daemon) attachmentDownload(profileID string, msg *protocol.AttachmentGetMessage) (*protocol.AttachmentGetResult, error) {
	if err := requireCanonicalUUID(msg.AttachmentID); err != nil {
		return nil, err
	}
	d.home.attachmentMu.Lock()
	defer d.home.attachmentMu.Unlock()
	a, err := d.finalizedAttachment(profileID, msg.AttachmentID)
	if err != nil {
		return nil, err
	}
	if msg.Offset < 0 || msg.Offset > a.Attachment.Bytes {
		return nil, fmt.Errorf("attachment bytes=%d, asked for offset %d", a.Attachment.Bytes, msg.Offset)
	}
	_, path := d.attachmentPaths(a)
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	size := min(attachmentChunkBytes, a.Attachment.Bytes-msg.Offset)
	data := make([]byte, int(size))
	if _, err := f.ReadAt(data, int64(msg.Offset)); err != nil {
		return nil, err
	}
	next := msg.Offset + size
	return &protocol.AttachmentGetResult{DataBase64: base64.StdEncoding.EncodeToString(data), NextOffset: next, Eof: next == a.Attachment.Bytes}, nil
}

func (d *Daemon) chatPictureFile(profileID string, session protocol.SessionID, id string) (mediaType, path string, err error) {
	a, err := d.profileStore(profileID).Attachment(id)
	if err != nil && profiles.CodeOf(err) != profiles.CodeCrossProfile {
		return "", "", err
	}
	if a == nil || a.State != store.AttachmentReady || a.Owner != (protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindChat, ID: string(session)}) {
		return "", "", fmt.Errorf("the picture %s is not in this chat", id)
	}
	_, path = d.attachmentPaths(*a)
	return a.Attachment.MediaType, path, nil
}

func (d *Daemon) chatPicture(profileID string, session protocol.SessionID, id string) (protocol.ChatPicture, error) {
	d.home.attachmentMu.Lock()
	defer d.home.attachmentMu.Unlock()
	mediaType, path, err := d.chatPictureFile(profileID, session, id)
	if err != nil {
		return protocol.ChatPicture{}, err
	}
	file, err := os.Open(path)
	if err != nil {
		return protocol.ChatPicture{}, err
	}
	defer file.Close()
	size, err := png.DecodeConfig(file)
	if err != nil {
		return protocol.ChatPicture{}, fmt.Errorf("the picture %s is not a PNG: %w", id, err)
	}
	return protocol.ChatPicture{ID: id, MediaType: mediaType, Width: size.Width, Height: size.Height}, nil
}

func (d *Daemon) chatPictures(profileID string, session protocol.SessionID, ids []string) ([]protocol.SessionPlacePicture, error) {
	if len(ids) == 0 {
		return nil, nil
	}
	d.home.attachmentMu.Lock()
	defer d.home.attachmentMu.Unlock()
	var pictures []protocol.SessionPlacePicture
	for _, id := range ids {
		mediaType, path, err := d.chatPictureFile(profileID, session, id)
		if err != nil {
			return nil, err
		}
		data, err := os.ReadFile(path)
		if err != nil {
			return nil, err
		}
		size, err := png.DecodeConfig(bytes.NewReader(data))
		if err != nil {
			return nil, fmt.Errorf("the picture %s is not a PNG: %w", id, err)
		}
		pictures = append(pictures, protocol.SessionPlacePicture{ID: id, MediaType: mediaType, Width: size.Width, Height: size.Height, DataBase64: base64.StdEncoding.EncodeToString(data)})
	}
	return pictures, nil
}

func (d *Daemon) attachmentDiscard(profileID string, msg *protocol.AttachmentDiscardMessage) error {
	if err := requireCanonicalUUID(msg.AttachmentID); err != nil {
		return err
	}
	d.home.attachmentMu.Lock()
	defer d.home.attachmentMu.Unlock()
	ps := d.profileStore(profileID)
	a, err := ps.Attachment(msg.AttachmentID)
	if err != nil {
		if profiles.CodeOf(err) == profiles.CodeCrossProfile {
			return nil
		}
		return err
	}
	if a == nil {
		return nil
	}
	if a.State == store.AttachmentCommitted {
		return fmt.Errorf("attachment %s was already sent and cannot be removed", msg.AttachmentID)
	}
	a.State = store.AttachmentDiscarded
	if err := ps.SaveAttachment(*a); err != nil && !errors.Is(err, store.ErrAttachmentNotSaved) {
		return err
	}
	return d.removeAttachmentFiles(*a)
}

func (d *Daemon) removeAttachmentFiles(a store.StoredAttachment) error {
	stage, final := d.attachmentPaths(a)
	for _, path := range []string{stage, final, final + phonePictureSuffix} {
		if err := os.Remove(path); err != nil && !os.IsNotExist(err) {
			return err
		}
	}
	return nil
}

func (d *Daemon) recoverAttachments() error {
	d.home.attachmentMu.Lock()
	defer d.home.attachmentMu.Unlock()
	if err := d.returnQuickCaptureFilesToTheirCaptures(); err != nil {
		return err
	}
	discarded, err := d.store.AttachmentsIn(store.AttachmentDiscarded)
	if err != nil {
		return err
	}
	for _, a := range discarded {
		if err := d.removeAttachmentFiles(a); err != nil {
			return err
		}
	}
	staged, err := d.store.AttachmentsIn(store.AttachmentStaged)
	if err != nil {
		return err
	}
	for _, a := range staged {
		if a.Owner.Kind == protocol.AttachmentOwnerKindAskRun {
			a.State = store.AttachmentDiscarded
			if err := d.store.SaveAttachment(a); err != nil {
				return err
			}
			if err := d.removeAttachmentFiles(a); err != nil {
				return err
			}
			continue
		}
		if err := d.recoverStagedAttachment(a); err != nil {
			return err
		}
	}
	return nil
}

func (d *Daemon) recoverStagedAttachment(a store.StoredAttachment) error {
	stage, final := d.attachmentPaths(a)
	media, size, err := attachmentFile(final, a.Attachment.Name)
	if os.IsNotExist(err) {
		a.Attachment.Bytes = 0
		if info, err := os.Stat(stage); err == nil {
			a.Attachment.Bytes = int(info.Size())
		} else if !os.IsNotExist(err) {
			return err
		}
		return d.store.SaveAttachment(a)
	}
	if err != nil {
		return err
	}
	if size != a.Attachment.Bytes {
		d.logf("attachment recovery left %s staged: expected %d bytes, found %d", a.Attachment.ID, a.Attachment.Bytes, size)
		return nil
	}
	if err := syncDir(filepath.Dir(final)); err != nil {
		d.logf("attachment recovery left %s staged: sync directory: %v", a.Attachment.ID, err)
		return nil
	}
	a.Attachment.MediaType = media
	a.State = store.AttachmentReady
	return d.store.SaveAttachment(a)
}

func (d *Daemon) returnQuickCaptureFilesToTheirCaptures() error {
	all, err := d.store.AttachmentsIn(store.AttachmentStaged, store.AttachmentReady, store.AttachmentCommitted, store.AttachmentDiscarded)
	if err != nil {
		return err
	}
	for _, a := range all {
		if a.Owner.Kind != protocol.AttachmentOwnerKindQuickCapture {
			continue
		}
		movedStage, movedFinal := d.attachmentStorePaths(a.ProfileID, a.Attachment.ID)
		stage, final := d.attachmentPaths(a)
		if err := returnFile(movedStage, stage); err != nil {
			return err
		}
		if err := returnFile(movedFinal, final); err != nil {
			return err
		}
	}
	return nil
}

func returnFile(from, to string) error {
	if _, err := os.Lstat(from); os.IsNotExist(err) {
		return nil
	} else if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(to), 0700); err != nil {
		return err
	}
	if err := os.Rename(from, to); err != nil {
		return err
	}
	if err := syncDir(filepath.Dir(to)); err != nil {
		return err
	}
	return syncDir(filepath.Dir(from))
}
