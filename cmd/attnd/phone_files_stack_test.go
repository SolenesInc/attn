package main_test

import (
	"encoding/json"
	"os"
	"path/filepath"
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

func TestAPhoneOpensAFileOfAnOutpostsChatAndOnlyItsKeptCopyWhileTheOutpostIsAway(t *testing.T) {
	t.Setenv("ATTN_TEST_CLOUD_URL", "")
	cloud := testworld.StartCloud(t)
	var kept <-chan struct{}
	pair := acpChatOutpostPair(t, func(p *testworld.OutpostPair) {
		p.Home.Vars = append(p.Home.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL)
		kept = p.Home.EveryPassOf(pausepoint.FileCopyKept)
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
