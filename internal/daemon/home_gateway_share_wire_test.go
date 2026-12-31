package daemon_test

import (
	"bytes"
	"encoding/base64"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func (p *testPhone) sharesChunk(share, file, name string, offset int, data []byte, isLast bool) homegateway.HomeGatewayShareFileResult {
	p.t.Helper()
	request := uuid.NewString()
	p.send(homegateway.HomeGatewayShareFile{Cmd: "share_file", RequestID: request, ShareID: share, FileID: file, Name: name, Offset: offset, DataBase64: base64.StdEncoding.EncodeToString(data), IsLast: isLast})
	var result homegateway.HomeGatewayShareFileResult
	p.answered(request, []string{"share_file_result"}, &result)
	return result
}

func (p *testPhone) sharesFile(share, name string, data []byte) string {
	p.t.Helper()
	file := uuid.NewString()
	if result := p.sharesChunk(share, file, name, 0, data, true); result.Error != nil || result.NextOffset != len(data) {
		p.t.Fatalf("sharing %s = %+v (error %q), want all %d bytes taken", name, result, protocol.Deref(result.Error), len(data))
	}
	return file
}

func (p *testPhone) sendsShare(share homegateway.HomeGatewayShareSend) string {
	p.t.Helper()
	share.Cmd, share.RequestID = "share_send", uuid.NewString()
	if share.FileIds == nil {
		share.FileIds = []string{}
	}
	p.send(share)
	var result homegateway.HomeGatewayShareSendResult
	p.answered(share.RequestID, []string{"share_send_result"}, &result)
	return protocol.Deref(result.Error)
}

func savesFile(t *testing.T, w *world, session, file string, want []byte) {
	t.Helper()
	saved := filepath.Join(t.TempDir(), "saved")
	var said string
	if err := w.Client().RunCommand("agent attachment", protocol.SessionID(session), map[string]any{"attachment": file, "out": saved}, &said); err != nil {
		t.Fatalf("the agent saves the shared file: %v", err)
	}
	if got, err := os.ReadFile(saved); err != nil || !bytes.Equal(got, want) {
		t.Fatalf("the agent saved %d bytes, %v; want the %d shared", len(got), err, len(want))
	}
}

func TestAPhoneSharesFilesInPiecesWithATerminalAgentWhichGetsThemOnce(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.TrustedApp()
	setSetting(t, app, "phone_access_enabled", "true")
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := w.Launched(session)
	awaitClaudeAtItsPrompt(app, session)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())

	share, picture := uuid.NewString(), uuid.NewString()
	drawing := testworld.NoisePNG(t, 1, 400, 300)
	half := len(drawing) / 2
	if first := phone.sharesChunk(share, picture, "Sketch.png", 0, drawing[:half], false); first.Error != nil || first.NextOffset != half {
		t.Fatalf("the first piece = %+v, want %d bytes taken", first, half)
	}
	send := homegateway.HomeGatewayShareSend{ShareID: share, SessionID: &session, Text: "Build this.", FileIds: []string{picture}}
	if refused := phone.sendsShare(send); refused == "" {
		t.Fatal("a share was sent with half a file")
	}
	if gap := phone.sharesChunk(share, picture, "Sketch.png", half+1, drawing[half+1:], true); gap.Error == nil {
		t.Fatalf("a piece after a gap was taken: %+v", gap)
	}
	phone.leave()
	phone = phone.back()
	if again := phone.sharesChunk(share, picture, "Sketch.png", 0, drawing[:half], false); again.Error != nil || again.NextOffset != half {
		t.Fatalf("a piece sent again on a new link = %+v (error %q)", again, protocol.Deref(again.Error))
	}
	if last := phone.sharesChunk(share, picture, "Sketch.png", half, drawing[half:], true); last.Error != nil || last.NextOffset != len(drawing) {
		t.Fatalf("the last piece = %+v (error %q)", last, protocol.Deref(last.Error))
	}
	plan := phone.sharesFile(share, "plan.md", []byte("# Plan\n"))
	send.FileIds = append(send.FileIds, plan)
	for range 2 {
		if refused := phone.sendsShare(send); refused != "" {
			t.Fatalf("send the share: %s", refused)
		}
	}
	told := agent.Prompted()
	for _, want := range []string{"Build this.", `File "Sketch.png" (image/png, `, "attn agent attachment " + picture + " --out <path>", `File "plan.md" (text/`, "attn agent attachment " + plan + " --out <path>"} {
		if !strings.Contains(told, want) {
			t.Errorf("the agent was told %q, missing %q", told, want)
		}
	}
	savesFile(t, w, session, picture, drawing)
	savesFile(t, w, session, plan, []byte("# Plan\n"))
	w.clock.Advance(time.Hour)
	savesFile(t, w, session, picture, drawing)

	agent.Reply("Read. <!-- attn:state=idle -->")
	if refused := phone.sendsShare(homegateway.HomeGatewayShareSend{ShareID: uuid.NewString(), SessionID: &session, Text: "https://example.com/next"}); refused != "" {
		t.Fatalf("share a link alone: %s", refused)
	}
	if next := agent.Prompted(); !strings.Contains(next, "https://example.com/next") || strings.Contains(next, "Build this.") {
		t.Fatalf("after a share sent twice, the agent was told %q, want the next one", next)
	}
}

func TestAPhonesShareReachesAChat(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.TrustedApp()
			setSetting(t, app, "phone_access_enabled", "true")
			session := fake.idle(t, w, app)
			phone, _ := welcomedPhone(t, w, app.SelectedProfile())
			share := uuid.NewString()
			drawing := testworld.NoisePNG(t, 2, 40, 30)
			picture := phone.sharesFile(share, "Sketch.png", drawing)
			if refused := phone.sendsShare(homegateway.HomeGatewayShareSend{ShareID: share, SessionID: &session, Text: "Build this.", FileIds: []string{picture}}); refused != "" {
				t.Fatal(refused)
			}
			if told := fake.prompted(t, w, session); !strings.Contains(told, "Build this.") || !strings.Contains(told, "attn agent attachment "+picture+" --out <path>") {
				t.Fatalf("the chat was told %q", told)
			}
			w.clock.Advance(time.Hour)
			savesFile(t, w, session, picture, drawing)
		})
	}
}

func TestAPhonesShareStartsACrewMemberBetweenSessions(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		writeCrewCharter(t, w, "trellis")
		w.restart()
		app, cli := w.TrustedApp(), w.Client()
		giveImportedMemberAHarness(t, cli, "trellis")
		setSetting(t, app, "phone_access_enabled", "true")
		phone, _ := welcomedPhone(t, w, app.SelectedProfile())
		member := crewRosterMember(t, cli, "trellis").ID
		if refused := phone.sendsShare(homegateway.HomeGatewayShareSend{ShareID: uuid.NewString(), CrewMember: &member, Text: "Read this later."}); refused != "" {
			t.Fatal(refused)
		}
		w.settle()
		day := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession)
		if day == "" {
			t.Fatal("a share did not start the member")
		}
		run := w.bootTerminalClaude(t, string(day))
		run.reply("Ready. <!-- attn:state=idle -->")
		if got := run.promptsContaining("Read this later."); got != 1 {
			t.Fatalf("the member was told of the share %d times, want once", got)
		}
	})
}

func TestAPhoneCannotShareTooMuchOrOutsideItsProfileAndKeepsNothingItGaveUp(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.TrustedApp()
	setSetting(t, app, "phone_access_enabled", "true")
	elsewhere := w.TrustedApp(string(createProfile(app, "Elsewhere").ID))
	theirs := w.Spawn(elsewhere, fakeagent.Claude, w.Path("theirs"))
	shell := w.Spawn(app, shellHarness, w.Path("shell"))
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())

	for name, share := range map[string]homegateway.HomeGatewayShareSend{
		"another profile's session": {SessionID: &theirs, Text: "hello"},
		"a shell":                   {SessionID: &shell, Text: "hello"},
		"nobody":                    {Text: "hello"},
		"an unknown crew member":    {CrewMember: protocol.Ptr("nobody"), Text: "hello"},
	} {
		share.ShareID = uuid.NewString()
		if refused := phone.sendsShare(share); refused == "" {
			t.Errorf("a share with %s was taken", name)
		}
	}

	share, file := uuid.NewString(), uuid.NewString()
	const limit = 50 << 20
	if over := phone.sharesChunk(share, file, "film.mov", limit, make([]byte, 1024), true); !strings.Contains(protocol.Deref(over.Error), "larger than 50 MB") {
		t.Fatalf("a piece past the limit = %+v (error %q), want the limit named", over, protocol.Deref(over.Error))
	}

	given := phone.sharesFile(share, "secret.txt", []byte("private words"))
	request := uuid.NewString()
	phone.send(homegateway.HomeGatewayShareDiscard{Cmd: "share_discard", RequestID: request, FileIds: []string{given}})
	var discarded homegateway.HomeGatewayShareDiscardResult
	phone.answered(request, []string{"share_discard_result"}, &discarded)
	if discarded.Error != nil {
		t.Fatal(*discarded.Error)
	}

	phone.sharesFile(uuid.NewString(), "forgotten.txt", []byte("private words"))
	if first := phone.sharesChunk(uuid.NewString(), uuid.NewString(), "begun.txt", 0, []byte("private"), false); first.Error != nil {
		t.Fatalf("the first piece = %q, want it taken", *first.Error)
	}
	w.clock.Advance(time.Hour)
	err := filepath.WalkDir(filepath.Join(w.Dir, "quick-captures"), func(path string, entry os.DirEntry, err error) error {
		if err == nil && !entry.IsDir() {
			t.Errorf("a share that was given up left %s", path)
		}
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
}
