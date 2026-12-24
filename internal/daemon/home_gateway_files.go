package daemon

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"image/png"
	"io"
	"net/url"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/files"
	"github.com/victorarias/attn/internal/filetypes"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
)

// phoneReadsPicturePixels: of 6,781 PNGs in seeds two are 102.7 million pixels and the next largest 32.8 million. Making a
// phone's copy of those took 1,118 MB for 3.1 s and 545 MB for 1.1 s.
const phoneReadsPicturePixels = 48 << 20

var errNothingLinksIt = errors.New("no link here leads to that file")

type phoneFiles struct {
	mu     sync.Mutex
	opened int
	open   map[string]files.File
}

func (p *phoneFiles) add(file files.File) string {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.open == nil {
		p.open = map[string]files.File{}
	}
	p.opened++
	id := strconv.Itoa(p.opened)
	p.open[id] = file
	return id
}

func (p *phoneFiles) get(id string) (files.File, bool) {
	p.mu.Lock()
	defer p.mu.Unlock()
	file, open := p.open[id]
	return file, open
}

func (p *phoneFiles) close(id string) {
	p.mu.Lock()
	defer p.mu.Unlock()
	delete(p.open, id)
}

func (d *Daemon) homeGatewayFileOpenLater(conn *homeGatewayConn, command homegateway.HomeGatewayFileOpen) error {
	d.life.Go("homeGatewayFileOpen", func() { _ = d.homeGatewayFileOpen(conn, command) })
	return nil
}

func (d *Daemon) homeGatewayFileOpen(conn *homeGatewayConn, command homegateway.HomeGatewayFileOpen) error {
	opened, err := d.openLinkedFile(conn, command.ShownBy, command.Target)
	if err != nil {
		return homeGatewaySend(conn, fileUnread(homeGatewayAddress{RequestID: command.RequestID}, err.Error()))
	}
	kind := phoneFileKind(opened.file.Info())
	if kind == homegateway.HomeGatewayFileKindPicture {
		opened.file, kind, err = d.phoneSizedPicture(conn.ctx, opened.file)
		if err != nil {
			return homeGatewaySend(conn, fileUnread(homeGatewayAddress{RequestID: command.RequestID}, err.Error()))
		}
	}
	info := opened.file.Info()
	answer := homegateway.HomeGatewayFileOpened{
		Event: "file_opened", RequestID: command.RequestID, File: conn.files.add(opened.file),
		Name: info.Name, Kind: kind, MediaType: phoneMediaType(info, kind), Bytes: int(info.Bytes), Version: info.Version,
	}
	if opened.kept != nil {
		answer.CopyMadeAt = protocol.Ptr(opened.kept.Made.UTC())
	}
	return homeGatewaySend(conn, answer)
}

func (d *Daemon) homeGatewayFileChunkLater(conn *homeGatewayConn, command homegateway.HomeGatewayFileChunk) error {
	d.life.Go("homeGatewayFileChunk", func() {
		frame, err := phoneFileChunk(conn, command)
		if err != nil {
			_ = homeGatewaySend(conn, fileUnread(homeGatewayAddress{RequestID: command.RequestID}, err.Error()))
			return
		}
		_ = conn.sendRaw(frame)
	})
	return nil
}

func phoneFileChunk(conn *homeGatewayConn, command homegateway.HomeGatewayFileChunk) ([]byte, error) {
	file, open := conn.files.get(command.File)
	if !open {
		return nil, errors.New("this file is closed; open its link again")
	}
	header, err := protocol.EncodeFileChunkFrame(protocol.FileChunkFrame{RequestID: command.RequestID})
	if err != nil {
		return nil, err
	}
	if most := cloudlink.MaxMessageBytes - len(header); command.Length < 1 || command.Length > most {
		return nil, fmt.Errorf("one read of a file is 1 to %d bytes, not %d", most, command.Length)
	}
	content, err := file.Read(conn.ctx, int64(command.Offset), int64(command.Length))
	if err != nil {
		return nil, err
	}
	defer content.Close()
	frame := append(header, make([]byte, command.Length)...)
	if _, err := io.ReadFull(content, frame[len(header):]); err != nil {
		if errors.Is(err, io.EOF) || errors.Is(err, io.ErrUnexpectedEOF) {
			err = files.ErrChanged
		}
		return nil, err
	}
	return frame, nil
}

func (d *Daemon) homeGatewayFileClose(conn *homeGatewayConn, command homegateway.HomeGatewayFileClose) error {
	conn.files.close(command.File)
	return nil
}

func fileUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayFileError{Event: "file_error", RequestID: to.RequestID, Message: why}
}

func (d *Daemon) openLinkedFile(conn *homeGatewayConn, shownBy homegateway.HomeGatewayFileShownBy, target string) (openFile, error) {
	ctx, profileID := conn.ctx, conn.phone.ProfileID
	holders := 0
	for _, holder := range []*string{shownBy.AskID, shownBy.SessionID, shownBy.SeedID, shownBy.SurfaceID, shownBy.Module} {
		if holder != nil {
			holders++
		}
	}
	switch {
	case holders != 1:
	case shownBy.AskID != nil:
		return d.openAskLink(ctx, profileID, *shownBy.AskID, target)
	case shownBy.SessionID != nil && shownBy.EntryID != nil:
		return d.openChatLink(ctx, profileID, protocol.SessionID(*shownBy.SessionID), *shownBy.EntryID, target)
	case shownBy.SeedID != nil:
		seed, err := d.homeGatewayProfileSeed(conn, *shownBy.SeedID)
		if err != nil {
			return openFile{}, err
		}
		return d.openSeedLink(ctx, profileID, seed.ID, target)
	case shownBy.SurfaceID != nil:
		shown, err := d.surfaceShowsFile(profileID, *shownBy.SurfaceID, target)
		if err != nil {
			return openFile{}, err
		}
		return d.openAddressed(ctx, profileID, shown.address(), nil)
	case shownBy.Module != nil && shownBy.ModuleData == nil:
		return d.openCardPicture(conn, *shownBy.Module, target)
	case shownBy.Module != nil:
		shown, err := d.moduleShowsFile(profileID, *shownBy.Module, *shownBy.ModuleData, target)
		if err != nil {
			return openFile{}, err
		}
		return d.openAddressed(ctx, profileID, shown.address(), nil)
	}
	return openFile{}, errors.New("file_open names one ask, one message of a chat, one seed, one surface, or one module")
}

func (d *Daemon) openCardPicture(conn *homeGatewayConn, module, src string) (openFile, error) {
	if !d.on(setting.ModulesEnabled) {
		return openFile{}, setting.ModulesEnabled.Refusal()
	}
	if !conn.cards.watches(module) {
		return openFile{}, fmt.Errorf("this phone shows no card of the module %s", module)
	}
	return d.openAddressed(conn.ctx, conn.phone.ProfileID, protocol.FileAddress{ModuleFile: &protocol.ModuleFileAddress{Module: module, Path: src}}, nil)
}

func (d *Daemon) openAskLink(ctx context.Context, profileID, askID, target string) (openFile, error) {
	stored, err := d.askShownTo(askID, profileID)
	if err != nil {
		return openFile{}, err
	}
	references := askReferences(stored)
	held := slices.IndexFunc(references, func(reference protocol.AskReference) bool {
		return reference.Kind == protocol.AskReferenceKindFile && reference.Text == target
	})
	if held < 0 {
		return openFile{}, errNothingLinksIt
	}
	linked := linkedFileOf(references[held])
	return d.openAddressed(ctx, profileID, linked.address(), &protocol.FileOwner{AskID: &askID})
}

func (d *Daemon) openChatLink(ctx context.Context, profileID string, session protocol.SessionID, entry, target string) (openFile, error) {
	shown := d.profileStore(profileID).GetSession(session)
	if shown == nil {
		return openFile{}, fmt.Errorf("session %s is not a session of this pairing's profile", session)
	}
	host, owner := d.sessionHost(session), &protocol.FileOwner{SessionID: &session}
	answer, err := Call[protocol.ChatLinkPathResult](ctx, d.router(), protocol.ChatLinkPathMessage{Cmd: protocol.CmdChatLinkPath, SessionID: session, Entry: entry, Target: target})
	if err == nil {
		return d.openAddressed(ctx, profileID, linkedFile{host: host, path: answer.Path}.address(), owner)
	}
	if !goneOrUnreachable(err) {
		return openFile{}, d.olderOutpost(host, err)
	}
	path, named := chatLinkPath(shown.Directory, target)
	if !named {
		return openFile{}, err
	}
	at, addressErr := d.fileAddress(profileID, linkedFile{host: host, path: path}.address())
	if addressErr != nil {
		return openFile{}, addressErr
	}
	return d.openKept(profileID, owner, at, err)
}

func (d *Daemon) olderOutpost(host string, err error) error {
	rejected, refused := errors.AsType[*bridge.CallRejected](err)
	if !refused || rejected.Code != bridge.UnknownChannelType {
		return err
	}
	outpost, unknown := d.machineByID(host)
	if unknown != nil {
		return err
	}
	return fmt.Errorf("%s runs an attn that cannot open its chats' files on a phone; update attn on %s", outpost.Name, outpost.Name)
}

func (d *Daemon) readChatLinkPath(ctx context.Context, msg protocol.ChatLinkPathMessage) (protocol.ChatLinkPathResult, error) {
	if _, err := d.chatOf(msg.SessionID); err != nil {
		return protocol.ChatLinkPathResult{}, err
	}
	log, err := d.chatLog()
	if err != nil {
		return protocol.ChatLinkPathResult{}, err
	}
	entry, _, err := log.Chat(string(msg.SessionID)).Entry(ctx, msg.Entry)
	if err != nil {
		return protocol.ChatLinkPathResult{}, err
	}
	said, byAgent := entry.Data.(chatlog.Assistant)
	if !byAgent || !slices.Contains(ask.LinkTargets(said.Text), msg.Target) {
		return protocol.ChatLinkPathResult{}, errNothingLinksIt
	}
	path, named := chatLinkPath(d.localDirectory(d.store.Get(msg.SessionID)), msg.Target)
	if !named {
		return protocol.ChatLinkPathResult{}, errNothingLinksIt
	}
	return protocol.ChatLinkPathResult{Path: path}, nil
}

func (d *Daemon) openSeedLink(ctx context.Context, profileID, seedID, target string) (openFile, error) {
	name, _, _ := strings.Cut(target, "#")
	if decoded, err := url.PathUnescape(name); err == nil {
		name = decoded
	}
	if name == "" || strings.ContainsAny(name, "/:~") {
		return openFile{}, errors.New("a phone opens only the files kept in this seed's own folder")
	}
	return d.openAddressed(ctx, profileID, protocol.FileAddress{SeedFile: &protocol.SeedFileAddress{SeedID: seedID, Filename: name}}, nil)
}

func phoneFileKind(info files.Info) homegateway.HomeGatewayFileKind {
	fileType := filetypes.Of(info.Name)
	switch {
	case info.MediaType == "image/tiff":
		return homegateway.HomeGatewayFileKindOther
	case slices.Contains(filetypes.Images(), fileType):
		return homegateway.HomeGatewayFileKindPicture
	case slices.Contains(filetypes.Videos(), fileType):
		return homegateway.HomeGatewayFileKindVideo
	case fileType == "pdf":
		return homegateway.HomeGatewayFileKindPdf
	case !info.Text:
		return homegateway.HomeGatewayFileKindOther
	case slices.Contains(filetypes.Markdown, fileType):
		return homegateway.HomeGatewayFileKindMarkdown
	}
	return homegateway.HomeGatewayFileKindText
}

func phoneMediaType(info files.Info, kind homegateway.HomeGatewayFileKind) string {
	switch kind {
	case homegateway.HomeGatewayFileKindPdf:
		return "application/pdf"
	case homegateway.HomeGatewayFileKindMarkdown, homegateway.HomeGatewayFileKindText:
		return "text/plain"
	}
	return info.MediaType
}

func (d *Daemon) phoneSizedPicture(ctx context.Context, file files.File) (files.File, homegateway.HomeGatewayFileKind, error) {
	info := file.Info()
	if info.MediaType != "image/png" {
		return file, homegateway.HomeGatewayFileKindPicture, nil
	}
	header, err := file.Read(ctx, 0, info.Bytes)
	if err != nil {
		return nil, "", err
	}
	size, err := png.DecodeConfig(header)
	header.Close()
	if err != nil {
		return file, homegateway.HomeGatewayFileKindOther, nil
	}
	pixels := size.Width * size.Height
	if info.Bytes <= phonePictureBytes && pixels <= phonePicturePixels {
		return file, homegateway.HomeGatewayFileKindPicture, nil
	}
	if pixels > phoneReadsPicturePixels {
		return file, homegateway.HomeGatewayFileKindOther, nil
	}
	reader, err := file.Read(ctx, 0, info.Bytes)
	if err != nil {
		return nil, "", err
	}
	defer reader.Close()
	content, err := io.ReadAll(reader)
	if err != nil {
		return nil, "", err
	}
	d.home.phonePictureMu.Lock()
	defer d.home.phonePictureMu.Unlock()
	var smaller bytes.Buffer
	if err := encodePhonePicture(&smaller, bytes.NewReader(content)); err != nil {
		return nil, "", err
	}
	info.MediaType, info.Bytes, info.Version = "image/jpeg", int64(smaller.Len()), info.Version+phonePictureSuffix
	return heldPicture{info: info, content: smaller.Bytes()}, homegateway.HomeGatewayFileKindPicture, nil
}

type heldPicture struct {
	info    files.Info
	content []byte
}

func (p heldPicture) Info() files.Info { return p.info }

func (p heldPicture) Read(_ context.Context, from, length int64) (io.ReadCloser, error) {
	return io.NopCloser(io.NewSectionReader(bytes.NewReader(p.content), from, length)), nil
}
