package daemon_test

import (
	"bytes"
	"encoding/json"
	"fmt"
	"image"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"

	"github.com/google/uuid"
)

func shownByAsk(id string) homegateway.HomeGatewayFileShownBy {
	return homegateway.HomeGatewayFileShownBy{AskID: &id}
}

func shownByMessage(session, entry string) homegateway.HomeGatewayFileShownBy {
	return homegateway.HomeGatewayFileShownBy{SessionID: &session, EntryID: &entry}
}

func shownBySeed(id string) homegateway.HomeGatewayFileShownBy {
	return homegateway.HomeGatewayFileShownBy{SeedID: &id}
}

// answered skips messages until one of events answers request.
func (p *testPhone) answered(request string, events []string, out any) {
	p.t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		frame := p.receive(guard, events[0])
		var head struct {
			Event     string `json:"event"`
			RequestID string `json:"request_id"`
		}
		if err := json.Unmarshal(frame, &head); err != nil {
			p.t.Fatalf("decode %s: %v", frame, err)
		}
		if head.RequestID != request {
			continue
		}
		if !slices.Contains(events, head.Event) {
			p.t.Fatalf("the home answered with %s, want one of %v", frame, events)
		}
		if err := json.Unmarshal(frame, out); err != nil {
			p.t.Fatalf("decode %s: %v", frame, err)
		}
		return
	}
}

// openFile presses the link target where shownBy shows it, and returns the opened file or the home's refusal.
func (p *testPhone) openFile(shownBy homegateway.HomeGatewayFileShownBy, target string) (opened homegateway.HomeGatewayFileOpened, refusal string) {
	p.t.Helper()
	request := uuid.NewString()
	p.send(homegateway.HomeGatewayFileOpen{Cmd: "file_open", RequestID: request, ShownBy: shownBy, Target: target})
	var answer struct {
		homegateway.HomeGatewayFileOpened
		Message string `json:"message"`
	}
	p.answered(request, []string{"file_opened", "file_error"}, &answer)
	return answer.HomeGatewayFileOpened, answer.Message
}

func (p *testPhone) opensFile(shownBy homegateway.HomeGatewayFileShownBy, target string) homegateway.HomeGatewayFileOpened {
	p.t.Helper()
	opened, refusal := p.openFile(shownBy, target)
	if refusal != "" {
		p.t.Fatalf("open %s: %s", target, refusal)
	}
	return opened
}

func (p *testPhone) refusedFile(what string, shownBy homegateway.HomeGatewayFileShownBy, target string) (refusal string) {
	p.t.Helper()
	opened, refusal := p.openFile(shownBy, target)
	if refusal == "" {
		p.t.Errorf("%s: %s opened as %+v, want it refused", what, target, opened)
	}
	p.t.Logf("%s: %q is refused: %s", what, target, refusal)
	return refusal
}

func (p *testPhone) askChunk(file string, offset, length int) (request string) {
	request = uuid.NewString()
	p.send(homegateway.HomeGatewayFileChunk{Cmd: "file_chunk", RequestID: request, File: file, Offset: offset, Length: length})
	return request
}

func (p *testPhone) chunkRefused(what, file string, offset, length int) {
	p.t.Helper()
	var refused homegateway.HomeGatewayFileError
	p.answered(p.askChunk(file, offset, length), []string{"file_error"}, &refused)
	p.t.Logf("%s: %s", what, refused.Message)
}

// readFile asks for every chunk of opened at once and joins them by the request each one answers.
func (p *testPhone) readFile(opened homegateway.HomeGatewayFileOpened) []byte {
	p.t.Helper()
	const length = 60_000
	content, waiting := make([]byte, opened.Bytes), map[string]int{}
	for offset := 0; offset < opened.Bytes; offset += length {
		waiting[p.askChunk(opened.File, offset, min(length, opened.Bytes-offset))] = offset
	}
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for len(waiting) > 0 {
		select {
		case chunk := <-p.fileChunks:
			offset, asked := waiting[chunk.RequestID]
			if !asked {
				p.t.Fatalf("a chunk answers %q, which the phone did not ask", chunk.RequestID)
			}
			copy(content[offset:], chunk.Bytes)
			delete(waiting, chunk.RequestID)
		case <-guard.C:
			p.t.Fatalf("%d chunks of %s did not come within fakeagent.HangGuard=%s", len(waiting), opened.Name, fakeagent.HangGuard)
		}
	}
	return content
}

func requireReads(t *testing.T, phone *testPhone, opened homegateway.HomeGatewayFileOpened, want []byte) {
	t.Helper()
	if got := phone.readFile(opened); !bytes.Equal(got, want) {
		t.Fatalf("%s reads as %d bytes that differ from the %d written", opened.Name, len(got), len(want))
	}
}

type askingWorld struct {
	*world
	app   *testworld.Peer
	phone *testPhone
	shop  string
	asker string
	kept  <-chan struct{}
}

func newAskingWorld(t *testing.T) *askingWorld {
	t.Helper()
	w, app := phoneWorld(t, fakeagent.Claude)
	setSetting(t, app, "asks_enabled", "true")
	kept := w.EveryPassOf(pausepoint.FileCopyKept)
	shop := t.TempDir()
	asker := w.Spawn(app, fakeagent.Claude, shop)
	w.Launched(asker)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	return &askingWorld{world: w, app: app, phone: phone, shop: shop, asker: asker, kept: kept}
}

func (w *askingWorld) ask(t *testing.T, markdown string) homegateway.HomeGatewayFileShownBy {
	t.Helper()
	asked, err := w.Client().AskOpen(protocol.SessionID(w.asker), "", markdown, "", w.shop)
	if err != nil {
		t.Fatal(err)
	}
	return shownByAsk(asked.ID)
}

func TestAPhoneOpensTheFilesAnAskLinksAndNoPathThatItDoesNot(t *testing.T) {
	w := newAskingWorld(t)
	picture, video := testworld.NoisePNG(t, 1, 40, 30), pictureBytes(5<<20)
	files := []struct {
		target    string
		name      string
		kind      homegateway.HomeGatewayFileKind
		mediaType string
		content   []byte
	}{
		{"shot.png", "shot.png", homegateway.HomeGatewayFileKindPicture, "image/png", picture},
		{"run.mp4", "run.mp4", homegateway.HomeGatewayFileKindVideo, "video/mp4", video},
		{"report.pdf", "report.pdf", homegateway.HomeGatewayFileKindPdf, "application/pdf", []byte("%PDF-1.7 the report")},
		{"plan.md", "plan.md", homegateway.HomeGatewayFileKindMarkdown, "text/plain", []byte("# The plan\n")},
		{"main.go:12", "main.go", homegateway.HomeGatewayFileKindText, "text/plain", []byte("package main\n")},
		{"page.html", "page.html", homegateway.HomeGatewayFileKindText, "text/plain", []byte("<script>alert(1)</script>\n")},
		{"logo.svg", "logo.svg", homegateway.HomeGatewayFileKindText, "text/plain", []byte("<svg onload='alert(1)'/>\n")},
		{"data.bin", "data.bin", homegateway.HomeGatewayFileKindOther, "application/octet-stream", []byte{0, 1, 2, 0xff}},
		{"empty.txt", "empty.txt", homegateway.HomeGatewayFileKindText, "text/plain", nil},
	}
	var body string
	for _, file := range files {
		writeFileAt(t, filepath.Join(w.shop, file.name), file.content)
		body += fmt.Sprintf("[a file](%s)\n", file.target)
	}
	writeFileAt(t, filepath.Join(w.shop, "secret.txt"), []byte("nothing links this"))
	inDataFolder := filepath.Join(w.Dir, "private.txt")
	writeFileAt(t, inDataFolder, []byte("attn's own"))
	shownBy := w.ask(t, body+"[data]("+inDataFolder+")\n")

	for _, file := range files {
		opened := w.phone.opensFile(shownBy, file.target)
		if opened.Name != file.name || opened.Kind != file.kind || opened.MediaType != file.mediaType || opened.Bytes != len(file.content) || opened.CopyMadeAt != nil {
			t.Errorf("%s opened as %+v, want the %s %s (%s) of %d bytes itself", file.target, opened, file.kind, file.name, file.mediaType, len(file.content))
		}
		requireReads(t, w.phone, opened, file.content)
	}
	w.phone.chunkRefused("more than a frame", w.phone.opensFile(shownBy, "run.mp4").File, 0, cloudlink.MaxMessageBytes)

	for _, target := range []string{"secret.txt", filepath.Join(w.shop, "secret.txt"), "file://" + filepath.Join(w.shop, "secret.txt"), filepath.Join(w.shop, "plan.md"), "../" + filepath.Base(w.shop) + "/plan.md", ""} {
		w.phone.refusedFile("a path the ask does not link", shownBy, target)
	}
	w.phone.refusedFile("a link into attn's data folder", shownBy, inDataFolder)
	w.phone.refusedFile("another ask's link", w.ask(t, "Nothing to read.\n"), "plan.md")
	w.phone.refusedFile("a link shown nowhere", homegateway.HomeGatewayFileShownBy{}, "plan.md")
	stranger, _ := welcomedPhone(t, w.world, string(createProfile(w.app, "Elsewhere").ID))
	stranger.refusedFile("a link of another profile's ask", shownBy, "plan.md")
}

func TestAPhoneOpensOnlyTheLinksThatAChatsAgentWrote(t *testing.T) {
	w, app := phoneWorld(t, fakeagent.Claude)
	turnChatsOn(t, app, fakeagent.Claude)
	shop := t.TempDir()
	session := w.Spawn(app, fakeagent.Claude, shop, inChat)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	for _, name := range []string{"said.txt", "earlier.txt", "typed.txt"} {
		writeFileAt(t, filepath.Join(shop, name), []byte(name))
	}
	say := func(request, words, reply string) {
		t.Helper()
		mark := len(app.Log())
		requireTalked(t, request, talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: words}))
		w.HeadlessTask().Answer(reply)
		turnEnded(app, session, mark)
	}
	say("first", "read [mine](typed.txt)", "I read [the earlier one](earlier.txt)")
	say("second", "and now?", "I wrote [the file](said.txt:3)")

	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	messages := map[string][]string{}
	for _, row := range phone.readChat(homegateway.HomeGatewayChatRows{SessionID: session}).Rows {
		messages[row.Tag] = append(messages[row.Tag], row.ID)
	}
	if len(messages["assistant"]) != 2 || len(messages["user"]) != 2 {
		t.Fatalf("the phone shows the messages %v, want two of each side", messages)
	}
	typed, earlier, said := shownByMessage(session, messages["user"][0]), shownByMessage(session, messages["assistant"][0]), shownByMessage(session, messages["assistant"][1])

	requireReads(t, phone, phone.opensFile(said, "said.txt:3"), []byte("said.txt"))
	requireReads(t, phone, phone.opensFile(earlier, "earlier.txt"), []byte("earlier.txt"))
	phone.refusedFile("a link the person typed", typed, "typed.txt")
	phone.refusedFile("a link of another message", said, "earlier.txt")
	phone.refusedFile("a path the message does not link", said, filepath.Join(shop, "said.txt"))
	phone.refusedFile("a message that is not there", shownByMessage(session, "nowhere"), "said.txt")
	phone.refusedFile("a chat without its message", homegateway.HomeGatewayFileShownBy{SessionID: &session}, "said.txt:3")
	stranger, _ := welcomedPhone(t, w, string(createProfile(app, "Elsewhere").ID))
	stranger.refusedFile("a link of another profile's chat", said, "said.txt:3")
}

func TestAPhoneIsToldWhichMachineNeedsAnUpdateToOpenItsChatsFiles(t *testing.T) {
	w, app := phoneWorld(t)
	host, _ := connectFarOutpost(t, w, app, func(conn *bridge.Conn, incoming bridge.NewChannel) {
		var header struct {
			Cmd string `json:"cmd"`
		}
		if json.Unmarshal(bridge.CallHeader(incoming), &header) == nil && header.Cmd == protocol.CmdChatLinkPath {
			_ = incoming.Reject(bridge.UnknownChannelType, "no machine part runs "+header.Cmd)
			return
		}
		answerBridgeCall(conn, incoming)
	})
	there := routedStart(app, "", host)
	there.Repository, there.Cwd = nil, "/srv/shop"
	app.Send(there)
	session := testworld.AwaitSession(app, string(there.ID), func(s protocol.Session) bool { return protocol.Deref(s.Host) == host }).ID
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	if opened, refusal := phone.openFile(shownByMessage(string(session), "said"), "report.pdf"); !strings.Contains(refusal, "update attn on far") {
		t.Errorf("a file of a chat on an older outpost opened as %+v with %q, want a sentence that names far and its update", opened, refusal)
	}
}

func TestAPhoneOpensASeedsOwnFilesAndNoPathFromASeed(t *testing.T) {
	w := newAskingWorld(t)
	planted, err := w.Client().SeedPlant(protocol.SessionID(w.asker), "The report", "See [the run](the%20run.txt).", "", "")
	if err != nil {
		t.Fatal(err)
	}
	source := filepath.Join(w.shop, "the run.txt")
	writeFileAt(t, source, []byte("it ran"))
	if _, err := w.Client().SeedFileTransfer(protocol.SessionID(w.asker), planted.ID, "copy", source, "", "", nil); err != nil {
		t.Fatal(err)
	}

	requireReads(t, w.phone, w.phone.opensFile(shownBySeed(planted.ID), "the%20run.txt"), []byte("it ran"))
	for _, target := range []string{source, "file://" + source, "../" + planted.ID + "/the%20run.txt", "~/the%20run.txt", "missing.txt", ""} {
		w.phone.refusedFile("a seed's link that names no file of its own", shownBySeed(planted.ID), target)
	}
	stranger, _ := welcomedPhone(t, w.world, string(createProfile(w.app, "Elsewhere").ID))
	if refusal := stranger.refusedFile("a file of another profile's seed", shownBySeed(planted.ID), "the%20run.txt"); strings.Contains(refusal, w.app.SelectedProfile()) {
		t.Errorf("a phone of another profile learns the seed's profile from %q", refusal)
	}
}

func TestAPhoneReadsOneVersionOfAFileUntilItClosesItAndTheKeptCopyOnceItIsGone(t *testing.T) {
	w := newAskingWorld(t)
	report := filepath.Join(w.shop, "report.txt")
	writeFileAt(t, report, []byte("the first report"))
	shownBy := w.ask(t, "Read [it](report.txt).\n")
	<-w.kept

	first := w.phone.opensFile(shownBy, "report.txt")
	w.phone.chunkRefused("nothing", first.File, 0, 0)
	w.phone.chunkRefused("past the end", first.File, first.Bytes, 1)
	writeFileAt(t, report, []byte("the second report, longer"))
	w.phone.chunkRefused("a file that changed", first.File, 0, first.Bytes)
	second := w.phone.opensFile(shownBy, "report.txt")
	if second.Version == first.Version {
		t.Errorf("both versions of the file open as version %s", first.Version)
	}
	requireReads(t, w.phone, second, []byte("the second report, longer"))
	w.phone.send(homegateway.HomeGatewayFileClose{Cmd: "file_close", File: second.File})
	w.phone.chunkRefused("a closed file", second.File, 0, second.Bytes)

	if err := os.Remove(report); err != nil {
		t.Fatal(err)
	}
	kept := w.phone.opensFile(shownBy, "report.txt")
	if kept.CopyMadeAt == nil || kept.Name != "report.txt" {
		t.Fatalf("a file that is gone opened as %+v, want report.txt's copy with the time it was made", kept)
	}
	requireReads(t, w.phone, kept, []byte("the first report"))
}

func TestALargePictureReachesAPhoneSmallerAndOneTooLargeToReadAsAPlainFile(t *testing.T) {
	w := newAskingWorld(t)
	large, huge := testworld.NoisePNG(t, 1, 1200, 600), flatPNG(t, 8_000, 8_000)
	writeFileAt(t, filepath.Join(w.shop, "large.png"), large)
	writeFileAt(t, filepath.Join(w.shop, "huge.png"), huge)
	shownBy := w.ask(t, "[large](large.png) [huge](huge.png)\n")

	opened := w.phone.opensFile(shownBy, "large.png")
	shown, format, err := image.DecodeConfig(bytes.NewReader(w.phone.readFile(opened)))
	if err != nil || opened.MediaType != "image/"+format || opened.Kind != homegateway.HomeGatewayFileKindPicture || opened.Bytes >= len(large) || shown.Width != 2*shown.Height {
		t.Errorf("a picture of %d bytes opened as %+v that decodes as a %d by %d %s: %v", len(large), opened, shown.Width, shown.Height, format, err)
	}
	if plain := w.phone.opensFile(shownBy, "huge.png"); plain.Kind != homegateway.HomeGatewayFileKindOther || plain.Bytes != len(huge) {
		t.Errorf("a picture of 64 million pixels opened as %+v, want its own %d bytes as a plain file", plain, len(huge))
	}
}
