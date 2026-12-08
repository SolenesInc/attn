package daemon

import (
	"context"
	"encoding/base64"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"strings"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

// 1 MiB chunks carried 10.6 to 12.2 MiB/s from a Mac outpost to oma over the bridge (spike s-7qqgjf, 2026-12-07).
const askCommandFileChunkBytes = 1 << 20

// A carry holds one chunk: from oma to ai-sandbox, 37 and 60 MiB files added about 10 MiB to the home daemon's RSS and
// 2 MiB to the outpost's, at 17.5 MiB/s (2026-12-08). The largest real recording is 36.7 MiB; 64 MiB takes about 4 s.
const askCommandFileLimit = 64 << 20

// readAskCommandFile reads a chunk of the file a command block names, on this machine.
func (d *Daemon) readAskCommandFile(_ context.Context, msg protocol.AskCommandFileReadMessage) (protocol.AskCommandFileReadResult, error) {
	name := msg.Path
	switch {
	case name == "~" || strings.HasPrefix(name, "~/"):
		home, err := os.UserHomeDir()
		if err != nil {
			return protocol.AskCommandFileReadResult{}, err
		}
		name = filepath.Join(home, strings.TrimPrefix(name, "~"))
	case !filepath.IsAbs(name):
		name = filepath.Join(msg.Folder, name)
	}
	info, err := os.Stat(name)
	if errors.Is(err, fs.ErrNotExist) {
		return protocol.AskCommandFileReadResult{}, fmt.Errorf("%s does not exist", name)
	}
	if err != nil {
		return protocol.AskCommandFileReadResult{}, err
	}
	if !info.Mode().IsRegular() {
		return protocol.AskCommandFileReadResult{}, fmt.Errorf("%s is not a file", name)
	}
	f, err := os.Open(name)
	if err != nil {
		return protocol.AskCommandFileReadResult{}, err
	}
	defer f.Close()
	if info, err = f.Stat(); err != nil {
		return protocol.AskCommandFileReadResult{}, err
	}
	size := int(info.Size())
	if msg.Offset < 0 || msg.Offset > size {
		return protocol.AskCommandFileReadResult{}, fmt.Errorf("%s holds %d bytes, so it has no offset %d", name, size, msg.Offset)
	}
	data := make([]byte, min(askCommandFileChunkBytes, size-msg.Offset))
	n, err := f.ReadAt(data, int64(msg.Offset))
	if n < len(data) {
		return protocol.AskCommandFileReadResult{}, fmt.Errorf("%s changed while attn read it: %v", name, err)
	}
	return protocol.AskCommandFileReadResult{Bytes: size, DataBase64: base64.StdEncoding.EncodeToString(data), Eof: msg.Offset+n == size}, nil
}

// carryAskCommandFile copies the file a block names from the block's machine into an attachment of the ask that the
// asking agent can save.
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
	read := protocol.AskCommandFileReadMessage{Cmd: protocol.CmdAskCommandFileRead, Host: optionalText(open.command.Host), Folder: open.command.Folder, Path: open.command.File}
	put := protocol.AttachmentPutMessage{AttachmentID: id, Owner: protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindAskRun, ID: open.stored.ID}, Name: path.Base(open.command.File)}
	size := -1
	for {
		chunk, err := Call[protocol.AskCommandFileReadResult](ctx, d.router(), read)
		if err != nil {
			return protocol.Attachment{}, err
		}
		if chunk.Bytes > askCommandFileLimit {
			return protocol.Attachment{}, fmt.Errorf("it holds %.1f MiB, and attn carries a file of at most %d MiB", float64(chunk.Bytes)/(1<<20), askCommandFileLimit>>20)
		}
		if size >= 0 && chunk.Bytes != size {
			return protocol.Attachment{}, fmt.Errorf("it changed from %d to %d bytes while attn carried it", size, chunk.Bytes)
		}
		size = chunk.Bytes
		put.Offset, put.DataBase64, put.Final = read.Offset, chunk.DataBase64, chunk.Eof
		carried, err := d.attachmentPut(profileID, &put)
		if err != nil {
			return protocol.Attachment{}, err
		}
		if chunk.Eof {
			return d.commitCarriedFile(profileID, put.AttachmentID)
		}
		read.Offset = carried.NextOffset
	}
}

func (d *Daemon) commitCarriedFile(profileID, id string) (protocol.Attachment, error) {
	d.attachmentMu.Lock()
	defer d.attachmentMu.Unlock()
	a, err := d.store.Attachment(id)
	if err != nil {
		return protocol.Attachment{}, err
	}
	if a == nil || a.ProfileID != profileID || a.State != store.AttachmentReady {
		return protocol.Attachment{}, fmt.Errorf("attachment %s is not ready", id)
	}
	a.State = store.AttachmentCommitted
	return a.Attachment, d.store.SaveAttachment(*a)
}
