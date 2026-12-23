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
	"time"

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
		Here:     d.nameOfThisMachine,
		Find:     d.findHeldFile,
		OpenHere: func(by files.Viewer, path string) (files.File, error) { return d.openPathHere(by.ProfileID, path) },
		Outpost:  func(host string) string { return d.machineFor(host).Outpost() },
		OpenOn:   d.openFileOnOutpost,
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
	case files.ModuleSource:
		profile, err := d.modulesProfile(command.Caller{Profile: by.ProfileID})
		if err != nil {
			return nil, err
		}
		return files.OpenInside(d.home.modules.Folder(profile, at.Module), at.Path)
	case files.SeedFile:
		return d.openSeedFile(by.ProfileID, at)
	case files.Brought:
		return openBrought(at.Path)
	default:
		return nil, errors.New("attn does not open this kind of file by its address yet")
	}
}

func openBrought(path string) (files.File, error) {
	name := filepath.Base(path)
	return files.OpenHeld(path, name, filetypes.MediaType(name))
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
	found, err := d.fsStore(root).Path(at.Path)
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
	shipped := path.Clean(at.Path)
	if _, bundled := source.Files[shipped]; !bundled {
		return nil, fmt.Errorf("%s is not a file in %s's files folder: %w", at.Path, at.Module, err)
	}
	return files.OpenBundled(path.Base(shipped), func() ([]byte, error) {
		source, err := d.home.modules.Running(profile, at.Module)
		return source.Files[shipped], err
	})
}

func (d *Daemon) openSeedFile(profileID string, at files.SeedFile) (files.File, error) {
	if err := d.requireSeedInProfile(at.SeedID, profileID, true); err != nil {
		return nil, err
	}
	name, err := seedFileName(at.Filename)
	if err != nil {
		return nil, err
	}
	_, dir, err := d.seedFileDir(at.SeedID, false)
	if err != nil {
		return nil, err
	}
	return files.OpenHeld(filepath.Join(dir, name), name, filetypes.MediaType(name))
}

func (d *Daemon) fileAddress(profileID string, wire protocol.FileAddress) (files.Address, error) {
	at, err := files.ParseAddress(wire)
	named, isPath := at.(files.Path)
	if err != nil || !isPath {
		return at, err
	}
	path := named.Path
	if outpost := d.machineFor(named.Host).Outpost(); outpost != "" {
		own, copied := d.notebookPathAtHome(profileID, outpost, path)
		if !copied {
			return at, nil
		}
		path = own
	}
	root, err := d.notebookRoot(profileID)
	if err != nil {
		return nil, err
	}
	expanded := files.FromHomeFolder(path)
	if inNotebook, inside := pathKeptUnder(root, expanded); inside {
		return files.NotebookFile{Path: filepath.ToSlash(inNotebook)}, nil
	}
	if d.fileCache.BroughtFor(profileID, filepath.Dir(expanded)) {
		return files.Brought{Path: expanded}, nil
	}
	if source, inside := d.moduleSourceAt(profileID, expanded); inside {
		return source, nil
	}
	return files.Path{Path: path}, nil
}

func (d *Daemon) moduleSourceAt(profileID, path string) (files.ModuleSource, bool) {
	inModules, inside := pathUnder(d.home.modules.Folder(profileID, ""), path)
	module, source, named := strings.Cut(filepath.ToSlash(inModules), "/")
	if !inside || !named || strings.HasPrefix(module, ".") {
		return files.ModuleSource{}, false
	}
	return files.ModuleSource{Module: module, Path: source}, true
}

func (d *Daemon) pathOn(ctx context.Context, by files.Viewer, outpost string, at files.Address, file files.File) string {
	addressed := d.addressedFiles()
	if here := addressed.HereOn(outpost, at, file); here != "" {
		return here
	}
	source, path := addressed.Place(at, file)
	if source != "" {
		return ""
	}
	copied, found := d.notebookPathOn(by.ProfileID, outpost, path)
	if !found {
		return ""
	}
	there, err := d.openFileOnOutpost(ctx, by, outpost, copied)
	if err != nil || there.Info().LeadsTo != "" || there.Info().Bytes != file.Info().Bytes {
		return ""
	}
	return copied
}

func (d *Daemon) handleFileOpen(client *wsClient, msg *protocol.FileOpenMessage) {
	scope, profileID := client.profileContext()
	result := protocol.FileOpenResultMessage{Event: protocol.EventFileOpenResult, RequestID: msg.RequestID}
	opened, err := d.openFileFor(scope, client, profileID, msg)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success, result.File = true, &opened
	}
	d.sendToClient(client, result)
}

func (d *Daemon) openFileFor(scope context.Context, client *wsClient, profileID string, msg *protocol.FileOpenMessage) (protocol.OpenedFile, error) {
	if !client.isTrustedAppClient() {
		return protocol.OpenedFile{}, errors.New("opening a file requires the authenticated attn app client")
	}
	open, err := d.openAddressed(scope, profileID, msg.Address, msg.ShownBy)
	if err != nil {
		return protocol.OpenedFile{}, err
	}
	at, file := open.at, open.file
	var copyMadeAt *string
	if open.kept != nil {
		copyMadeAt = protocol.Ptr(open.kept.Made.UTC().Format(time.RFC3339Nano))
	}
	info := file.Info()
	outpost, place := d.addressedFiles().Place(at, file)
	opened := protocol.OpenedFile{
		Ticket: d.fileTickets.Issue(scope, at, file), Name: info.Name, MediaType: info.MediaType, Bytes: int(info.Bytes), Version: info.Version, Text: info.Text, CopyMadeAt: copyMadeAt,
	}
	if place != "" {
		opened.Place = &protocol.PathAddress{Host: d.store.WireHost(outpost), Path: place}
	}
	if info.LeadsTo != "" {
		opened.LeadsTo = protocol.Ptr(info.LeadsTo)
	}
	if here := d.pathOn(scope, files.Viewer{ProfileID: profileID}, client.relayedFrom(), at, file); here != "" {
		opened.PathHere = protocol.Ptr(here)
	}
	return opened, nil
}

type openFile struct {
	at   files.Address
	file files.File
	kept *files.Kept
}

func (d *Daemon) openAddressed(ctx context.Context, profileID string, address protocol.FileAddress, shownBy *protocol.FileOwner) (openFile, error) {
	at, err := d.fileAddress(profileID, address)
	if err != nil {
		return openFile{}, err
	}
	file, err := d.addressedFiles().Open(ctx, files.Viewer{ProfileID: profileID}, at)
	if err != nil {
		return d.openKept(profileID, shownBy, at, err)
	}
	return openFile{at: at, file: file}, nil
}

func (d *Daemon) openKept(profileID string, shownBy *protocol.FileOwner, at files.Address, failed error) (openFile, error) {
	kept, held := d.keptCopy(profileID, shownBy, at, failed)
	if !held {
		return openFile{}, failed
	}
	file, err := openBrought(kept.Path)
	return openFile{at: files.Brought{Path: kept.Path}, file: file, kept: &kept}, err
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
	Profile string `json:"profile,omitempty"`
	Path    string `json:"path"`
	Version string `json:"version,omitempty"`
	From    int64  `json:"from,omitempty"`
	Length  int64  `json:"length,omitempty"`
}

type fileAnswer struct {
	Info    files.Info    `json:"info"`
	NoFile  *files.NoFile `json:"no_file,omitempty"`
	Error   string        `json:"error,omitempty"`
	Changed bool          `json:"changed,omitempty"`
	Send    bool          `json:"send,omitempty"`
	Path    string        `json:"path,omitempty"`
}

type outpostFile struct {
	d          *Daemon
	by         files.Viewer
	host, path string
	info       files.Info
}

func (d *Daemon) openFileOnOutpost(ctx context.Context, by files.Viewer, host, path string) (files.File, error) {
	info, stream, err := d.readOnOutpost(ctx, host, fileRead{Profile: by.ProfileID, Path: path})
	if err != nil {
		return nil, err
	}
	return outpostFile{d: d, by: by, host: host, path: path, info: info}, stream.Close()
}

func (f outpostFile) Info() files.Info { return f.info }

func (f outpostFile) Read(ctx context.Context, from, length int64) (io.ReadCloser, error) {
	_, stream, err := f.d.readOnOutpost(ctx, f.host, fileRead{Profile: f.by.ProfileID, Path: f.path, Version: f.info.Version, From: from, Length: length})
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
	if _, refused := errors.AsType[*bridge.CallRejected](err); refused {
		return nil, fileAnswer{}, fmt.Errorf("%s: %w", name, err)
	}
	if err != nil {
		return nil, fileAnswer{}, &outpostUnreachableError{message: fmt.Sprintf("%s: %v", name, err)}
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
		return answer, &outpostUnreachableError{message: err.Error()}
	}
	return answer, json.Unmarshal(line, &answer)
}

func (e *fileExchange) refusal(answer fileAnswer) error {
	switch {
	case answer.Changed:
		return files.ErrChanged
	case answer.NoFile != nil:
		answer.NoFile.Machine = e.outpost
		return answer.NoFile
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
		err = d.sendFile(ctx, stream, *request.Read)
	}
	if err != nil {
		return
	}
	_ = stream.CloseWrite()
	_, _ = io.Copy(io.Discard, stream)
}

func (d *Daemon) sendFile(ctx context.Context, stream io.Writer, read fileRead) error {
	info, content, err := d.readPathHere(ctx, read)
	answer := fileAnswer{Info: info, Changed: errors.Is(err, files.ErrChanged)}
	if err != nil && !errors.As(err, &answer.NoFile) {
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

func (d *Daemon) openPathHere(profileID, path string) (files.File, error) {
	path = files.FromHomeFolder(path)
	if d.fileCache.BroughtFor(profileID, filepath.Dir(path)) {
		return openBrought(path)
	}
	if root, err := d.notebookRoot(profileID); err == nil {
		if inNotebook, inside := pathKeptUnder(root, path); inside {
			return files.OpenInside(root, inNotebook)
		}
	}
	if err := d.refuseOtherProfilesNotebook(profileID, path); err != nil {
		return nil, err
	}
	return files.OpenPath(path, config.DataDir())
}

func pathKeptUnder(folder, path string) (string, bool) {
	rel, inside := pathUnder(folder, path)
	return rel, inside && resolvesUnder(folder, path)
}

func resolvesUnder(folder, path string) bool {
	_, inside := pathUnder(canonicalizeForComparison(folder), canonicalizeForComparison(path))
	return inside
}

func (d *Daemon) refuseOtherProfilesNotebook(profileID, path string) error {
	if own, err := d.notebookRoot(profileID); err == nil && resolvesUnder(own, path) {
		return nil
	}
	for root := range d.notebookRoots() {
		if resolvesUnder(root, path) {
			return fmt.Errorf("%s is in another profile's Notebook", path)
		}
	}
	return nil
}

func (d *Daemon) readPathHere(ctx context.Context, read fileRead) (files.Info, io.ReadCloser, error) {
	file, err := d.openPathHere(read.Profile, read.Path)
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
