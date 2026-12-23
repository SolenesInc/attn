package daemon

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"path"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/files"
	"github.com/victorarias/attn/internal/filetypes"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	fileChannel       = "file"
	fileTicketChannel = "file-ticket"
	forgetFilesCall   = "file-forget"
	fileTicketPath    = "/file/"
	filePolicy        = "default-src 'none'; sandbox"
)

func (d *Daemon) addressedFiles() *files.Files {
	return &files.Files{
		DataFolder: config.DataDir(),
		Find:       d.findHeldFile,
		Outpost:    func(host string) string { return d.machineFor(host).Outpost() },
		OpenOn:     d.openFileOnOutpost,
	}
}

func (d *Daemon) findHeldFile(by files.Viewer, at files.Address) (files.File, error) {
	switch at := at.(type) {
	case files.AskPicture:
		if _, err := d.askShownTo(at.AskID, by.ProfileID); err != nil {
			return nil, err
		}
		mediaType, copied, err := askImageCopy(at.AskID, at.Path)
		if err != nil {
			return nil, err
		}
		return files.OpenHeld(copied, path.Base(at.Path), mediaType)
	case files.Attachment:
		return d.openAttachment(by.ProfileID, at.ID)
	case files.NotebookFile:
		return d.openNotebookFile(by.ProfileID, at)
	case files.ModuleFile:
		return d.openModuleFile(by.ProfileID, at)
	default:
		return nil, errors.New("attn does not open this kind of file by its address yet")
	}
}

func (d *Daemon) openAttachment(profileID, id string) (files.File, error) {
	a, err := d.finalizedAttachment(profileID, id)
	if err != nil {
		return nil, err
	}
	_, stored := d.attachmentPaths(a)
	return files.OpenHeld(stored, path.Base(a.Attachment.Name), a.Attachment.MediaType)
}

func (d *Daemon) openNotebookFile(profileID string, at files.NotebookFile) (files.File, error) {
	root, err := d.fsRootIn(profileID, at.Root)
	if err != nil {
		return nil, err
	}
	found, _, err := d.fsStore(root).File(at.Path)
	if err != nil {
		return nil, err
	}
	name := filepath.Base(found)
	return files.OpenHeld(found, name, filetypes.MediaType(name))
}

func (d *Daemon) openModuleFile(profileID string, at files.ModuleFile) (files.File, error) {
	profile, err := d.modulesProfile(command.Caller{Profile: profileID})
	if err != nil {
		return nil, err
	}
	source, err := d.home.modules.Running(profile, at.Module)
	if err != nil {
		return nil, refusedModule(err)
	}
	written, err := files.OpenInside(d.home.modules.FilesFolder(profile, at.Module), at.Path)
	if err == nil {
		return written, nil
	}
	clean, _ := cleanModuleAssetPath(at.Path)
	if _, bundled := source.Files[clean]; !bundled {
		return nil, fmt.Errorf("%s is not a file in %s's files folder: %w", at.Path, at.Module, err)
	}
	return files.OpenBundled(path.Base(clean), func() ([]byte, error) {
		source, err := d.home.modules.Running(profile, at.Module)
		return source.Files[clean], err
	})
}

func (d *Daemon) handleFileOpen(client *wsClient, msg *protocol.FileOpenMessage) {
	scope, profileID := client.profileContext()
	result := protocol.FileOpenResultMessage{Event: protocol.EventFileOpenResult, RequestID: msg.RequestID}
	opened, err := d.openFileFor(scope, client, profileID, msg.Address)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success, result.File = true, &opened
	}
	d.sendToClient(client, result)
}

func (d *Daemon) openFileFor(scope context.Context, client *wsClient, profileID string, address protocol.FileAddress) (protocol.OpenedFile, error) {
	if !client.isTrustedAppClient() {
		return protocol.OpenedFile{}, errors.New("opening a file requires the authenticated attn app client")
	}
	at, err := files.ParseAddress(address)
	if err != nil {
		return protocol.OpenedFile{}, err
	}
	addressed := d.addressedFiles()
	file, err := addressed.Open(scope, files.Viewer{ProfileID: profileID}, at)
	if err != nil {
		return protocol.OpenedFile{}, err
	}
	info := file.Info()
	opened := protocol.OpenedFile{
		Ticket: d.fileTickets.Issue(scope, at, file), Name: info.Name, MediaType: info.MediaType, Bytes: int(info.Bytes), Version: info.Version,
	}
	if here := addressed.HereOn(client.relayedFrom(), at, file); here != "" {
		opened.PathHere = protocol.Ptr(here)
	}
	return opened, nil
}

func (d *Daemon) handleFileTicket(w http.ResponseWriter, r *http.Request) {
	if d.dialsHome() {
		d.relayFileTicketToHome(w, r)
		return
	}
	d.serveFileTicket(w, r)
}

func (d *Daemon) serveFileTicket(w http.ResponseWriter, r *http.Request) {
	setNoStoreHeaders(w.Header())
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Referrer-Policy", "no-referrer")
	w.Header().Set("Content-Security-Policy", filePolicy)
	w.Header().Set("Cross-Origin-Resource-Policy", "same-origin")
	if r.Method != http.MethodGet {
		http.Error(w, "a file ticket only reads its file", http.StatusMethodNotAllowed)
		return
	}
	if !fromOwnOrigin(r) {
		http.Error(w, "a file ticket answers no other origin", http.StatusForbidden)
		return
	}
	issued, ok := d.fileTickets.Get(strings.TrimPrefix(r.URL.Path, fileTicketPath))
	if !ok {
		http.Error(w, "this file ticket has ended; open the file again", http.StatusNotFound)
		return
	}
	ctx, cancel := context.WithCancel(r.Context())
	defer cancel()
	defer context.AfterFunc(issued.Scope, cancel)()
	files.Serve(w, r.WithContext(ctx), issued.File)
}

func fromOwnOrigin(r *http.Request) bool {
	if origin := r.Header.Get("Origin"); origin != "" && origin != "http://"+r.Host {
		return false
	}
	site := r.Header.Get("Sec-Fetch-Site")
	return site == "" || site == "same-origin" || site == "none"
}

func (d *Daemon) relayFileTicketToHome(w http.ResponseWriter, r *http.Request) {
	home, name, err := d.homeConn(d.enrollmentStatus())
	if err != nil {
		http.Error(w, err.Error(), http.StatusBadGateway)
		return
	}
	channel, requests, err := home.Open(r.Context(), fileTicketChannel, nil)
	if err != nil {
		http.Error(w, name+": "+err.Error(), http.StatusBadGateway)
		return
	}
	out := r.Clone(r.Context())
	out.RequestURI = ""
	answer, done, err := roundTripOverChannel(home.Bulk(r.Context(), channel, requests), out)
	if err != nil {
		http.Error(w, name+": "+err.Error(), http.StatusBadGateway)
		return
	}
	defer done()
	relayAnswer(w, answer)
}

func (d *Daemon) fileTicketBridgeHandler(slot *bridgeSessionSlot) func(*bridge.Conn, bridge.NewChannel) {
	return func(conn *bridge.Conn, incoming bridge.NewChannel) {
		session := slot.Get()
		if ok, stopping := session.Serve("fileTicketRelay", func(ctx context.Context) { d.serveFileTicketChannel(ctx, conn, incoming) }); !ok {
			rejectBridgeChannel(incoming, stopping)
		}
	}
}

func (d *Daemon) serveFileTicketChannel(ctx context.Context, conn *bridge.Conn, incoming bridge.NewChannel) {
	served, relay, err := socketPair()
	if err != nil {
		_ = incoming.Reject(bridge.ResourceShortage, err.Error())
		return
	}
	channel, requests, err := incoming.Accept()
	if err != nil {
		_ = served.Close()
		_ = relay.Close()
		return
	}
	stream := conn.Bulk(ctx, channel, requests)
	defer stream.Close()
	goTransport(func() {
		_ = (&http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			w.Header().Set("Connection", "close")
			d.serveFileTicket(w, r)
		})}).Serve(newOneConnListener(served))
	})
	splice(ctx, relay, stream)
}

type fileRequest struct {
	Read *fileRead `json:"read,omitempty"`
	Put  *filePut  `json:"put,omitempty"`
}

type filePut struct {
	Key  files.Key  `json:"key"`
	Info files.Info `json:"info"`
}

type fileRead struct {
	Path    string `json:"path"`
	Version string `json:"version,omitempty"`
	From    int64  `json:"from,omitempty"`
	Length  int64  `json:"length,omitempty"`
}

type fileAnswer struct {
	Info    files.Info `json:"info"`
	Error   string     `json:"error,omitempty"`
	Changed bool       `json:"changed,omitempty"`
	Send    bool       `json:"send,omitempty"`
	Path    string     `json:"path,omitempty"`
}

type outpostFile struct {
	d          *Daemon
	host, path string
	info       files.Info
}

func (d *Daemon) openFileOnOutpost(ctx context.Context, host, path string) (files.File, error) {
	info, stream, err := d.readOnOutpost(ctx, host, fileRead{Path: path})
	if err != nil {
		return nil, err
	}
	return outpostFile{d: d, host: host, path: path, info: info}, stream.Close()
}

func (f outpostFile) Info() files.Info { return f.info }

func (f outpostFile) Read(ctx context.Context, from, length int64) (io.ReadCloser, error) {
	_, stream, err := f.d.readOnOutpost(ctx, f.host, fileRead{Path: f.path, Version: f.info.Version, From: from, Length: length})
	return stream, err
}

type fileExchange struct {
	*bridge.BulkStream
	reader  *bufio.Reader
	outpost string
}

func (d *Daemon) exchangeFile(ctx context.Context, host string, request fileRequest) (*fileExchange, fileAnswer, error) {
	conn, name, err := d.outpostConn(host)
	if err != nil {
		return nil, fileAnswer{}, err
	}
	payload, err := json.Marshal(request)
	if err != nil {
		return nil, fileAnswer{}, err
	}
	channel, requests, err := conn.Open(ctx, fileChannel, payload)
	if err != nil {
		return nil, fileAnswer{}, fmt.Errorf("%s: %w", name, err)
	}
	stream := conn.Bulk(ctx, channel, requests)
	exchange := &fileExchange{BulkStream: stream, reader: bufio.NewReader(stream), outpost: name}
	answer, err := exchange.next()
	if err != nil {
		err = fmt.Errorf("%s: read the file's answer: %w", name, err)
	} else {
		err = exchange.refusal(answer)
	}
	if err != nil {
		_ = stream.Close()
		return nil, fileAnswer{}, err
	}
	return exchange, answer, nil
}

func (e *fileExchange) next() (fileAnswer, error) {
	var answer fileAnswer
	line, err := e.reader.ReadBytes('\n')
	if err != nil {
		return answer, err
	}
	return answer, json.Unmarshal(line, &answer)
}

func (e *fileExchange) refusal(answer fileAnswer) error {
	switch {
	case answer.Changed:
		return files.ErrChanged
	case answer.Error != "":
		return fmt.Errorf("%s: %s", e.outpost, answer.Error)
	}
	return nil
}

func (d *Daemon) readOnOutpost(ctx context.Context, host string, read fileRead) (files.Info, io.ReadCloser, error) {
	exchange, answer, err := d.exchangeFile(ctx, host, fileRequest{Read: &read})
	if err != nil {
		return files.Info{}, nil, err
	}
	return answer.Info, &wholeStream{Reader: exchange.reader, Closer: exchange, left: read.Length}, nil
}

type wholeStream struct {
	io.Reader
	io.Closer
	left int64
}

func (s *wholeStream) Read(p []byte) (int, error) {
	if s.left == 0 {
		return 0, io.EOF
	}
	n, err := s.Reader.Read(p[:min(int64(len(p)), s.left)])
	s.left -= int64(n)
	if err == io.EOF && s.left > 0 {
		err = files.ErrCutShort
	}
	return n, err
}

func (d *Daemon) fileBridgeHandler(conn *bridge.Conn, incoming bridge.NewChannel) {
	d.serveOutpostChannel(conn, incoming, "fileRead", func(ctx context.Context, _ *bridgeSession) {
		d.serveFileChannel(ctx, conn, incoming)
	})
}

func (d *Daemon) serveFileChannel(ctx context.Context, conn *bridge.Conn, incoming bridge.NewChannel) {
	var request fileRequest
	if json.Unmarshal(incoming.ExtraData(), &request) != nil || (request.Read == nil) == (request.Put == nil) {
		_ = incoming.Reject(bridge.Prohibited, "the file channel reads a file or takes one")
		return
	}
	channel, requests, err := incoming.Accept()
	if err != nil {
		return
	}
	stream := conn.Bulk(ctx, channel, requests)
	defer stream.Close()
	if request.Put != nil {
		err = d.takeFile(ctx, stream, *request.Put)
	} else {
		err = sendFile(ctx, stream, *request.Read)
	}
	if err != nil {
		return
	}
	_ = stream.CloseWrite()
	_, _ = io.Copy(io.Discard, stream)
}

func sendFile(ctx context.Context, stream io.Writer, read fileRead) error {
	info, content, err := readPathHere(ctx, read)
	answer := fileAnswer{Info: info, Changed: errors.Is(err, files.ErrChanged)}
	if err != nil {
		answer.Error = err.Error()
	}
	if content != nil {
		defer content.Close()
	}
	if err := json.NewEncoder(stream).Encode(answer); err != nil || content == nil {
		return err
	}
	_, err = io.Copy(stream, content)
	return err
}

func readPathHere(ctx context.Context, read fileRead) (files.Info, io.ReadCloser, error) {
	file, err := files.OpenPath(read.Path, config.DataDir())
	if err != nil {
		return files.Info{}, nil, err
	}
	info := file.Info()
	if read.Version != "" && read.Version != info.Version {
		return info, nil, files.ErrChanged
	}
	content, err := file.Read(ctx, read.From, read.Length)
	return info, content, err
}
