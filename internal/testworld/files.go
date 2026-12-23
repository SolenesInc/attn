package testworld

import (
	"encoding/json"
	"io"
	"net/http"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/protocol"
)

// PathOn is the address of a file on a machine, where "" is the home.
func PathOn(host, path string) protocol.FileAddress {
	address := protocol.PathAddress{Path: path}
	if host != "" {
		address.Host = protocol.Ptr(host)
	}
	return protocol.FileAddress{Path: &address}
}

// PictureOf is the address of a picture an ask shows.
func PictureOf(ask, path string) protocol.FileAddress {
	return protocol.FileAddress{AskPicture: &protocol.AskPictureAddress{AskID: ask, Path: path}}
}

// AttachmentOf is the address of a file the person sent, by the attachment's id.
func AttachmentOf(id string) protocol.FileAddress {
	return protocol.FileAddress{Attachment: &protocol.AttachmentAddress{ID: id}}
}

// NotebookFile is the address of a file under a folder, where "" is the profile's Notebook.
func NotebookFile(root, path string) protocol.FileAddress {
	address := protocol.NotebookFileAddress{Path: path}
	if root != "" {
		address.Root = protocol.Ptr(root)
	}
	return protocol.FileAddress{NotebookFile: &address}
}

// ModuleFile is the address of a file a module's programs wrote or the module ships.
func ModuleFile(module, path string) protocol.FileAddress {
	return protocol.FileAddress{ModuleFile: &protocol.ModuleFileAddress{Module: module, Path: path}}
}

// SeedFileOf is the address of a file kept with a seed.
func SeedFileOf(seed, filename string) protocol.FileAddress {
	return protocol.FileAddress{SeedFile: &protocol.SeedFileAddress{SeedID: seed, Filename: filename}}
}

func OpenFile(p *Peer, address protocol.FileAddress) protocol.FileOpenResultMessage {
	id := uuid.NewString()
	return Request(p, protocol.FileOpenMessage{Cmd: protocol.CmdFileOpen, RequestID: id, Address: address},
		protocol.EventFileOpenResult, func(r protocol.FileOpenResultMessage) bool { return r.RequestID == id })
}

// OpenFileShownBy opens a file as the app does from a link of an ask or a chat.
func OpenFileShownBy(p *Peer, owner protocol.FileOwner, address protocol.FileAddress) protocol.FileOpenResultMessage {
	id := uuid.NewString()
	return Request(p, protocol.FileOpenMessage{Cmd: protocol.CmdFileOpen, RequestID: id, Address: address, ShownBy: &owner},
		protocol.EventFileOpenResult, func(r protocol.FileOpenResultMessage) bool { return r.RequestID == id })
}

// Brought is the answer to one file_bring, with the progress events that came before it.
type Brought struct {
	protocol.FileBringResultMessage
	Progress []protocol.FileBringProgressMessage
}

// StartBringing asks for a file on a machine, where a nil host is p's own, and returns the request's id.
func StartBringing(p *Peer, address protocol.FileAddress, host *string) string {
	id := uuid.NewString()
	p.Send(protocol.FileBringMessage{Cmd: protocol.CmdFileBring, RequestID: id, Address: address, Host: host})
	return id
}

// AwaitBrought waits for the answer to the file_bring that id names.
func AwaitBrought(p *Peer, id string) Brought {
	p.T.Helper()
	brought := Brought{FileBringResultMessage: Await(p, protocol.EventFileBringResult, func(r protocol.FileBringResultMessage) bool { return r.RequestID == id })}
	for _, raw := range p.Log() {
		var progress protocol.FileBringProgressMessage
		if json.Unmarshal(raw, &progress) == nil && progress.Event == protocol.EventFileBringProgress && progress.RequestID == id {
			brought.Progress = append(brought.Progress, progress)
		}
	}
	return brought
}

// BringFile brings a file to a machine, where a nil host is p's own.
func BringFile(p *Peer, address protocol.FileAddress, host *string) Brought {
	p.T.Helper()
	return AwaitBrought(p, StartBringing(p, address, host))
}

// RequestTicket asks this machine's daemon for the file a ticket names, as the app on this
// machine does. The caller closes the body.
func (w *World) RequestTicket(ticket string, header map[string]string) *http.Response {
	w.T.Helper()
	request, err := http.NewRequest(http.MethodGet, "http://"+w.WSAddr+"/file/"+ticket, nil)
	if err != nil {
		w.T.Fatal(err)
	}
	for name, value := range header {
		request.Header.Set(name, value)
	}
	answer, err := (&http.Client{Transport: &http.Transport{DisableKeepAlives: true}}).Do(request)
	if err != nil {
		w.T.Fatalf("GET /file/<ticket>: %v", err)
	}
	return answer
}

// ReadFile opens a file from p, an app on this machine, and reads all of it.
func (w *World) ReadFile(p *Peer, address protocol.FileAddress) []byte {
	w.T.Helper()
	opened := OpenFile(p, address)
	if !opened.Success {
		w.T.Fatalf("open %+v: %s", address, protocol.Deref(opened.Error))
	}
	return w.ReadOpened(*opened.File)
}

// ReadOpened reads all of a file that an app on this machine opened.
func (w *World) ReadOpened(opened protocol.OpenedFile) []byte {
	w.T.Helper()
	answer := w.RequestTicket(opened.Ticket, nil)
	defer answer.Body.Close()
	content, err := io.ReadAll(answer.Body)
	if err != nil || answer.StatusCode != http.StatusOK || len(content) != opened.Bytes {
		w.T.Fatalf("reading %s answered %s with %d of its %d bytes: %v", opened.Name, answer.Status, len(content), opened.Bytes, err)
	}
	return content
}
