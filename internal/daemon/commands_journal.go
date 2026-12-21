package daemon

import (
	"context"
	"errors"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) journalCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"journal append": command.Typed(d.runJournalAppend),
	}
}

func (d *Daemon) runJournalAppend(_ context.Context, c command.Caller, a command.JournalAppendArgs) (any, error) {
	entry := strings.TrimSpace(a.Text)
	if entry == "" {
		return nil, command.Usage("{text} is required")
	}
	date := strings.TrimSpace(a.Date)
	if date == "" {
		date = time.Now().Format("2006-01-02")
	}
	fail := func(err error) error { return errors.New("journal append: " + err.Error()) }
	profileID, err := d.sessionNotebookProfile(c.Session)
	if err != nil {
		return nil, fail(err)
	}
	nbStore, err := d.notebookStoreFor(profileID)
	if err != nil {
		return nil, fail(err)
	}
	rel, err := notebook.JournalPath(date)
	if err != nil {
		return nil, fail(err)
	}
	record := func() {
		d.profileStore(profileID).RecordFileActivity(store.FileActivity{
			ProfileID: profileID,
			Host:      d.store.MachineID(),
			Path:      filepath.Join(nbStore.Root(), filepath.FromSlash(rel)),
			Source:    store.FileActivitySourceEdited,
			SessionID: c.Session,
			At:        time.Now(),
		})
	}
	hash, live, err := d.appendLiveJournal(nbStore.Root(), rel, date, entry, d.sessionAuthor(c.Session))
	if err != nil {
		return nil, fail(err)
	}
	if live {
		record()
		return protocol.JournalAppendResult{RelPath: rel, Hash: hash}, nil
	}
	d.mutateRoot(nbStore.Root(), func() []notebook.SelfWrite {
		if rel, hash, err = nbStore.AppendJournal(date, entry); err != nil {
			return nil
		}
		return []notebook.SelfWrite{{Rel: rel, Hash: hash}}
	})
	if err != nil {
		return nil, fail(err)
	}
	record()
	d.broadcastFsChanged(nbStore.Root(), originAgent, rel)
	return protocol.JournalAppendResult{RelPath: rel, Hash: hash}, nil
}
