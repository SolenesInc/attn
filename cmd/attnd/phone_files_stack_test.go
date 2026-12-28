package main_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func (p *chatPhone) lastSaid(session string) homegateway.HomeGatewayFileShownBy {
	p.t.Helper()
	request := uuid.NewString()
	p.socket.Send(homegateway.HomeGatewayChatRows{Cmd: "chat_rows", RequestID: request, SessionID: session})
	var frame protocol.ChatRowsFrame
	p.take("the chat's rows", func(message []byte) bool {
		decoded, err := protocol.DecodeChatRowsFrame(message)
		frame = decoded
		return err == nil && decoded.RequestID == request
	})
	raw, err := courier.Inflate(frame.Page)
	if err != nil {
		p.t.Fatal(err)
	}
	var page struct {
		Rows []courierRow `json:"rows"`
	}
	if err := json.Unmarshal(raw, &page); err != nil {
		p.t.Fatal(err)
	}
	var said string
	for _, row := range page.Rows {
		if row.Tag == "assistant" {
			said = row.ID
		}
	}
	return homegateway.HomeGatewayFileShownBy{SessionID: &session, EntryID: &said}
}

func (p *chatPhone) openFile(shownBy homegateway.HomeGatewayFileShownBy, target string) (opened homegateway.HomeGatewayFileOpened, content, refusal string) {
	p.t.Helper()
	request := uuid.NewString()
	p.socket.Send(homegateway.HomeGatewayFileOpen{Cmd: "file_open", RequestID: request, ShownBy: shownBy, Target: target})
	raw := p.take("the answer to "+target, func(message []byte) bool {
		var answer phoneAnswer
		return json.Unmarshal(message, &answer) == nil && answer.RequestID == request
	})
	var refused homegateway.HomeGatewayFileError
	if json.Unmarshal(raw, &refused) == nil && refused.Event == "file_error" {
		return opened, "", refused.Message
	}
	if err := json.Unmarshal(raw, &opened); err != nil {
		p.t.Fatal(err)
	}
	p.socket.Send(homegateway.HomeGatewayFileChunk{Cmd: "file_chunk", RequestID: request, File: opened.File, Length: opened.Bytes})
	p.take("the bytes of "+target, func(message []byte) bool {
		chunk, err := protocol.DecodeFileChunkFrame(message)
		content = string(chunk.Bytes)
		return err == nil && chunk.RequestID == request
	})
	return opened, content, ""
}

func (p *chatPhone) filesOf(session string) []string {
	p.t.Helper()
	request := uuid.NewString()
	p.socket.Send(homegateway.HomeGatewaySessionFiles{Cmd: "session_files", RequestID: request, SessionID: session})
	var listed homegateway.HomeGatewaySessionFilesResult
	p.take("the session's files", func(message []byte) bool {
		var result homegateway.HomeGatewaySessionFilesResult
		if json.Unmarshal(message, &result) != nil || result.Event != "session_files_result" || result.RequestID != request {
			return false
		}
		listed = result
		return true
	})
	if listed.Error != nil {
		p.t.Fatal(*listed.Error)
	}
	var paths []string
	for _, file := range listed.Files {
		paths = append(paths, file.Path)
	}
	return paths
}

func TestAPhoneOpensAFileOfAnOutpostsChatAndOnlyItsKeptCopyWhileTheOutpostIsAway(t *testing.T) {
	t.Setenv("ATTN_TEST_CLOUD_URL", "")
	cloud := testworld.StartCloud(t)
	var kept <-chan struct{}
	pair := acpChatOutpostPair(t, func(p *testworld.OutpostPair) {
		p.Home.Vars = append(p.Home.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
		kept = p.Home.EveryPassOf(pausepoint.FileCopyKept)
		writeAskFile(t, filepath.Join(p.Home.Notebook, "plan.md"), "# Synced plan\n")
	})
	shop := t.TempDir()
	chat := pair.Home.Spawn(pair.App, fakeagent.Codex, shop, inChat, onOutpost(pair))
	testworld.AwaitSession(pair.App, chat, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	report := filepath.Join(shop, "report.txt")
	writeAskFile(t, report, "first")
	mark := len(pair.App.Log())
	sendToChat(t, pair.App, chat, "report", "[the report](report.txt)")
	<-kept
	testworld.AwaitSessionSince(pair.App, mark, chat, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	phone := pairChatPhone(t, pair.App, cloud)
	said := phone.lastSaid(chat)

	if listed := phone.filesOf(chat); !slices.Equal(listed, []string{report}) {
		t.Fatalf("the files of the outpost's chat are %q, want %q", listed, report)
	}
	asSession := homegateway.HomeGatewayFileShownBy{SessionID: &chat}
	if _, content, refusal := phone.openFile(asSession, report); content != "first" {
		t.Fatalf("the listed file reads %q (%s), want the file on the outpost", content, refusal)
	}
	theirs := t.TempDir()
	away := filepath.Join(theirs, "report.txt")
	writeAskFile(t, away, "theirs")
	if err := os.Remove(report); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(away, report); err != nil {
		t.Fatal(err)
	}
	if _, content, refusal := phone.openFile(asSession, report); !strings.Contains(refusal, "is a link to a file") {
		t.Errorf("a link out of the outpost's folder reads %q (%s), want a refusal", content, refusal)
	}
	if err := os.Remove(report); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(theirs, filepath.Join(shop, "data")); err != nil {
		t.Fatal(err)
	}
	subDir := filepath.Join(shop, "sub", "dir")
	if err := os.MkdirAll(subDir, 0o755); err != nil {
		t.Fatal(err)
	}
	outpostNote := filepath.Join(outpostCopyPlacement(pair.Outpost, "notebook", pair.Home.Notebook), "plan.md")
	mark = len(pair.App.Log())
	sendToChat(t, pair.App, chat, "data", "See data/report.txt, sub/dir and "+outpostNote+".")
	answering := testworld.AwaitSessionSince(pair.App, mark, chat, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	testworld.AwaitStateAfter(pair.App, answering, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	through := filepath.Join(shop, "data", "report.txt")
	listed := phone.filesOf(chat)
	if !slices.Contains(listed, through) || !slices.Contains(listed, outpostNote) {
		t.Fatalf("the files of the outpost's chat are %q, want also %q and %q", listed, through, outpostNote)
	}
	if slices.Contains(listed, subDir) {
		t.Errorf("the files of the outpost's chat include folder %q: %q", subDir, listed)
	}
	if _, content, refusal := phone.openFile(asSession, through); !strings.Contains(refusal, "is a link to a file") {
		t.Errorf("a linked folder out of the outpost's folder reads %q (%s), want a refusal", content, refusal)
	}
	if _, content, refusal := phone.openFile(asSession, outpostNote); content != "# Synced plan\n" || refusal != "" {
		t.Errorf("a synced Notebook file named by an outpost session reads %q (%s), want its content", content, refusal)
	}

	writeAskFile(t, report, "changed")
	if opened, content, refusal := phone.openFile(said, "report.txt"); content != "changed" || opened.CopyMadeAt != nil {
		t.Fatalf("the phone read %q (%s) from %+v, want the file on the outpost", content, refusal, opened)
	}
	if err := os.Remove(report); err != nil {
		t.Fatal(err)
	}
	if opened, content, refusal := phone.openFile(said, "report.txt"); content != "first" || opened.CopyMadeAt == nil {
		t.Fatalf("with the file gone the phone read %q (%s) from %+v, want its copy", content, refusal, opened)
	}

	writeAskFile(t, filepath.Join(shop, "unsaid.txt"), "nothing links this")
	events := pair.App.EventCount()
	pair.Outpost.Stop()
	outpostReachSince(pair.App, events, "outpost", protocol.OutpostReachUnreachable)
	stopRetries := pair.Home.FireTimers(bridge.RetryTimer)
	defer stopRetries()
	if opened, content, refusal := phone.openFile(said, "report.txt"); content != "first" || opened.CopyMadeAt == nil {
		t.Fatalf("with the outpost away the phone read %q (%s) from %+v, want its copy", content, refusal, opened)
	}
	if _, content, refusal := phone.openFile(said, "unsaid.txt"); refusal == "" {
		t.Errorf("with the outpost away the phone read %q from a file that nothing links", content)
	}
}
