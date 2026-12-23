package daemon

import (
	"context"
	"encoding/base64"
	"fmt"
	"io"
	"path"
	"path/filepath"
	"strings"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/files"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

// A carry holds one chunk: from oma to ai-sandbox, 37 and 60 MiB files added about 10 MiB to the home daemon's RSS and
// 2 MiB to the outpost's, at 17.5 MiB/s (2026-12-08).
const askCommandFileChunkBytes = 1 << 20

// The largest real recording is 36.7 MiB (2026-12-08); 64 MiB takes about 4 s at 17.5 MiB/s.
const askCommandFileLimit = 64 << 20

func (d *Daemon) openAskCommandFile(ctx context.Context, command ask.Command, profileID string) (files.File, error) {
	name := command.File
	switch {
	case name == "~" || strings.HasPrefix(name, "~/"):
		home, err := d.machineHome(d.machineFor(command.Host).ID())
		if err != nil {
			return nil, err
		}
		name = filepath.Join(home, strings.TrimPrefix(name, "~"))
	case !filepath.IsAbs(name):
		name = filepath.Join(command.Folder, name)
	}
	return d.addressedFiles().Open(ctx, files.Viewer{ProfileID: profileID}, files.Path{Host: command.Host, Path: name})
}

func (d *Daemon) carryAskCommandFile(ctx context.Context, open askCommandOpen, profileID string) (protocol.Attachment, error) {
	id := uuid.NewString()
	carried, err := d.carryAskCommandFileInto(ctx, open, profileID, id)
	if err != nil {
		if discardErr := d.attachmentDiscard(profileID, &protocol.AttachmentDiscardMessage{AttachmentID: id}); discardErr != nil {
			d.logf("ask commands: discarding the unfinished carry %s: %v", id, discardErr)
		}
	}
	return carried, err
}

func (d *Daemon) carryAskCommandFileInto(ctx context.Context, open askCommandOpen, profileID, id string) (protocol.Attachment, error) {
	file, err := d.openAskCommandFile(ctx, open.command, profileID)
	if err != nil {
		return protocol.Attachment{}, err
	}
	left := file.Info().Bytes
	if left > askCommandFileLimit {
		return protocol.Attachment{}, fmt.Errorf("it holds %.1f MiB, and attn carries a file of at most %d MiB", float64(left)/(1<<20), askCommandFileLimit>>20)
	}
	content, err := file.Read(ctx, 0, left)
	if err != nil {
		return protocol.Attachment{}, err
	}
	defer content.Close()
	put := protocol.AttachmentPutMessage{AttachmentID: id, Owner: protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindAskRun, ID: open.stored.ID}, Name: path.Base(open.command.File)}
	buffer := make([]byte, min(left, askCommandFileChunkBytes))
	for {
		chunk := buffer[:min(left, askCommandFileChunkBytes)]
		if _, err := io.ReadFull(content, chunk); err != nil {
			return protocol.Attachment{}, err
		}
		left -= int64(len(chunk))
		put.DataBase64, put.Final = base64.StdEncoding.EncodeToString(chunk), left == 0
		carried, err := d.attachmentPut(profileID, &put)
		if err != nil {
			return protocol.Attachment{}, err
		}
		if put.Final {
			return d.commitCarriedFile(profileID, put.AttachmentID)
		}
		put.Offset = carried.NextOffset
	}
}

func (d *Daemon) commitCarriedFile(profileID, id string) (protocol.Attachment, error) {
	d.home.attachmentMu.Lock()
	defer d.home.attachmentMu.Unlock()
	ps := d.profileStore(profileID)
	a, err := ps.Attachment(id)
	if err != nil {
		return protocol.Attachment{}, err
	}
	if a == nil || a.ProfileID != profileID || a.State != store.AttachmentReady {
		return protocol.Attachment{}, fmt.Errorf("attachment %s is not ready", id)
	}
	a.State = store.AttachmentCommitted
	return a.Attachment, ps.SaveAttachment(*a)
}
