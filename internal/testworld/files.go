package testworld

import (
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

func OpenFile(p *Peer, address protocol.FileAddress) protocol.FileOpenResultMessage {
	id := uuid.NewString()
	return Request(p, protocol.FileOpenMessage{Cmd: protocol.CmdFileOpen, RequestID: id, Address: address},
		protocol.EventFileOpenResult, func(r protocol.FileOpenResultMessage) bool { return r.RequestID == id })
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
	answer := w.RequestTicket(opened.File.Ticket, nil)
	defer answer.Body.Close()
	content, err := io.ReadAll(answer.Body)
	if err != nil || answer.StatusCode != http.StatusOK || len(content) != opened.File.Bytes {
		w.T.Fatalf("reading %s answered %s with %d of its %d bytes: %v", opened.File.Name, answer.Status, len(content), opened.File.Bytes, err)
	}
	return content
}
