package daemon

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/document"
	"github.com/victorarias/attn/internal/machinename"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

// askReferences resolves the places the subject the agent wrote and markdown name against the ask's place, with
// every ~ path read on its machine. A reference in the subject has line 0.
// writtenIn is where the markdown was written; a relative link must name the same file from there as from the place.
func (d *Daemon) askReferences(subject, markdown string, place ask.Place, writtenIn, askID string) ([]protocol.AskReference, error) {
	machines, err := d.machineNames()
	if err != nil {
		return nil, err
	}
	references, err := ask.References(subject, machines, place)
	if lineErr := (*document.LineError)(nil); errors.As(err, &lineErr) {
		return nil, protocol.Refuse(protocol.RefusalInvalidInput, "the subject: %s", lineErr.Message)
	} else if err != nil {
		return nil, err
	}
	for i := range references {
		references[i].Line = 0
	}
	inMarkdown, err := ask.References(markdown, machines, place)
	if err != nil {
		return nil, err
	}
	references = append(references, inMarkdown...)
	if writtenIn != place.BaseDir {
		there, err := ask.References(markdown, machines, ask.Place{Host: place.Host, BaseDir: writtenIn})
		if err != nil {
			return nil, err
		}
		if !slices.EqualFunc(inMarkdown, there, sameReference) {
			return nil, protocol.Refuse(protocol.RefusalInvalidInput, "the user's view resolves the ask's links against %s, where %s was opened; name each file the amendment links by its absolute path", place.BaseDir, askID)
		}
	}
	homes := map[string]string{}
	for i, reference := range references {
		if reference.Path != "~" && !strings.HasPrefix(reference.Path, "~/") {
			continue
		}
		host := protocol.Deref(reference.Host)
		if _, known := homes[host]; !known {
			if homes[host], err = d.machineHome(host); err != nil {
				return nil, protocol.Refuse(protocol.RefusalWrongState, "%s names %s, and %s did not say where ~ is there: %v; name the file by its absolute path", whereInAsk(reference), reference.Text, d.outpostName(host), err)
			}
		}
		references[i].Path = filepath.Join(homes[host], strings.TrimPrefix(reference.Path, "~"))
	}
	d.tagViews(references)
	return references, nil
}

// tagViews makes each linked markdown file written in the view language a
// view, which the app draws beside the question, while views show in asks.
func (d *Daemon) tagViews(references []protocol.AskReference) {
	if !d.on(setting.ViewsEnabled) || !d.on(setting.ArtifactsEnabled) {
		return
	}
	for i, reference := range references {
		if ext := strings.ToLower(filepath.Ext(reference.Path)); reference.Kind != protocol.AskReferenceKindFile || (ext != ".md" && ext != ".markdown") {
			continue
		}
		read := protocol.TileDocumentReadMessage{Cmd: protocol.CmdTileDocumentRead, Path: reference.Path}
		if host := d.machineFor(protocol.Deref(reference.Host)).Outpost(); host != "" {
			read.Host = protocol.Ptr(host)
		}
		document, err := Call[protocol.TileDocument](d.life.Context(), d.router(), read)
		if err != nil {
			d.logf("ask link %s: whether it is a view: %v", reference.Text, err)
			continue
		}
		if document.View != nil {
			references[i].Kind = protocol.AskReferenceKindView
		}
	}
}

func whereInAsk(reference protocol.AskReference) string {
	if reference.Line == 0 {
		return "the subject"
	}
	return fmt.Sprintf("line %d", reference.Line)
}

func sameReference(a, b protocol.AskReference) bool {
	return a.Kind == b.Kind && a.Text == b.Text && protocol.Deref(a.Host) == protocol.Deref(b.Host) && a.Path == b.Path && a.Line == b.Line
}

var errNoHomeFolder = errors.New("it has no home folder")

func (d *Daemon) machineHome(host string) (string, error) {
	if host == d.store.MachineID() {
		return os.UserHomeDir()
	}
	shell, err := Call[protocol.TerminalShellResult](context.Background(), d.router(), protocol.TerminalShellMessage{Cmd: protocol.CmdTerminalShell, Host: host})
	if err != nil {
		return "", err
	}
	if shell.Home == "" {
		return "", errNoHomeFolder
	}
	return shell.Home, nil
}

// machineNamesByHost names each machine by the host the wire carries it as: "" for this daemon's own.
func (d *Daemon) machineNamesByHost() map[string]string {
	names := map[string]string{}
	machines, err := d.machineNames()
	if err != nil {
		d.logf("asks: reading machine names: %v", err)
	}
	for _, m := range machines {
		name := m.Name
		if name == "" {
			name = machinename.HomeName
		}
		names[protocol.Deref(d.store.WireHost(m.ID))] = name
	}
	return names
}

// wireReferences are stored references as the protocol carries them: no host for this daemon's own machine.
func (d *Daemon) wireReferences(stored []protocol.AskReference) []protocol.AskReference {
	out := make([]protocol.AskReference, len(stored))
	for i, reference := range stored {
		reference.Host = d.store.WireHost(protocol.Deref(reference.Host))
		out[i] = reference
	}
	return out
}
