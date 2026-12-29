package main_test

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func (p *chatPhone) putAttachment(owner homegateway.HomeGatewayAttachmentOwner, name string, data []byte) (string, homegateway.HomeGatewayAttachmentPutResult) {
	p.t.Helper()
	id := uuid.NewString()
	request := uuid.NewString()
	p.socket.Send(homegateway.HomeGatewayAttachmentPut{
		Cmd: "attachment_put", RequestID: request, Owner: owner, AttachmentID: id, Name: name,
		Offset: 0, DataBase64: base64.StdEncoding.EncodeToString(data), IsLast: true,
	})
	var result homegateway.HomeGatewayAttachmentPutResult
	p.take("attachment_put_result "+request, func(message []byte) bool {
		result = homegateway.HomeGatewayAttachmentPutResult{}
		return json.Unmarshal(message, &result) == nil && result.Event == "attachment_put_result" && result.RequestID == request
	})
	return id, result
}

func (p *chatPhone) discardAttachment(id string) homegateway.HomeGatewayAttachmentDiscardResult {
	p.t.Helper()
	request := uuid.NewString()
	p.socket.Send(homegateway.HomeGatewayAttachmentDiscard{Cmd: "attachment_discard", RequestID: request, AttachmentID: id})
	var result homegateway.HomeGatewayAttachmentDiscardResult
	p.take("attachment_discard_result "+request, func(message []byte) bool {
		result = homegateway.HomeGatewayAttachmentDiscardResult{}
		return json.Unmarshal(message, &result) == nil && result.Event == "attachment_discard_result" && result.RequestID == request
	})
	return result
}

func (p *chatPhone) bringChatFile(session, id string) homegateway.HomeGatewayChatFileBringResult {
	p.t.Helper()
	request := uuid.NewString()
	p.socket.Send(homegateway.HomeGatewayChatFileBring{Cmd: "chat_file_bring", RequestID: request, SessionID: session, AttachmentID: id})
	var result homegateway.HomeGatewayChatFileBringResult
	p.take("chat_file_bring_result "+request, func(message []byte) bool {
		result = homegateway.HomeGatewayChatFileBringResult{}
		return json.Unmarshal(message, &result) == nil && result.Event == "chat_file_bring_result" && result.RequestID == request
	})
	return result
}

func TestAPhoneAttachesPicturesAndBringsFilesToAnOutpostChat(t *testing.T) {
	t.Setenv("ATTN_TEST_CLOUD_URL", "")
	cloud := testworld.StartCloud(t)
	pair := acpChatOutpostPair(t, func(p *testworld.OutpostPair) { p.Home.Vars = append(p.Home.Vars, "ATTN_CLOUD_URL="+cloud.HomeURL) })
	app := pair.App
	session := pair.Home.Spawn(app, fakeagent.Codex, pair.Outpost.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	phone := pairChatPhone(t, app, cloud)

	owner := homegateway.HomeGatewayAttachmentOwner{Kind: homegateway.HomeGatewayAttachmentOwnerKindChat, ID: session}

	photo := testworld.NoisePNG(t, 1, 20, 20)
	picID, picPut := phone.putAttachment(owner, "outpost-photo.png", photo)
	if picPut.Error != nil || protocol.Deref(picPut.MediaType) != "image/png" || protocol.Deref(picPut.Width) != 20 || protocol.Deref(picPut.Height) != 20 {
		t.Fatalf("outpost PNG upload = %+v (error %q), want image/png 20x20", picPut, protocol.Deref(picPut.Error))
	}
	if sent := phone.do("send picture to outpost chat", "pic-1", homegateway.SubmitPrompt{
		Cmd: "submit_prompt", RequestID: "pic-1", SessionID: session, Text: "Inspect this", Pictures: []string{picID},
	}); !sent.Delivered {
		t.Fatalf("sending picture to outpost chat failed: %s", protocol.Deref(sent.Message))
	}
	if got := pair.Outpost.AwaitACPRead(acpPrompt); !slices.Equal(got.Images, []string{base64.StdEncoding.EncodeToString(photo)}) {
		t.Fatalf("outpost agent received %d images, want the uploaded picture", len(got.Images))
	}
	if refused := phone.discardAttachment(picID); refused.Error == nil || !strings.Contains(*refused.Error, "already sent") {
		t.Fatalf("discarding sent outpost chat picture = %+v, want refusal naming already sent", refused)
	}
	if refused := phone.bringChatFile(session, picID); refused.Error == nil {
		t.Fatalf("chat_file_bring on sent outpost chat picture = %+v, want refusal", refused)
	}
	if shown := phone.picture(session, picID); !bytes.Equal(shown, photo) {
		t.Fatalf("outpost picture readback after refused discard = %d bytes, want %d", len(shown), len(photo))
	}

	pdfBytes := []byte("%PDF-1.4\noutpost file content\n%%EOF\n")
	pdfID, pdfPut := phone.putAttachment(owner, "outpost-report.pdf", pdfBytes)
	if pdfPut.Error != nil || protocol.Deref(pdfPut.MediaType) != "application/pdf" || pdfPut.Width != nil || pdfPut.Height != nil {
		t.Fatalf("outpost PDF upload = %+v (error %q)", pdfPut, protocol.Deref(pdfPut.Error))
	}

	pair.Disconnect()
	if failed := phone.bringChatFile(session, pdfID); failed.Error == nil {
		t.Fatalf("chat_file_bring succeeded while outpost was disconnected: %+v", failed)
	}

	mark := app.EventCount()
	pair.Reconnect()
	stopRetries := pair.Home.FireTimers(bridge.RetryTimer)
	outpostReachSince(app, mark, "outpost", protocol.OutpostReachReachable)
	stopRetries()

	brought := phone.bringChatFile(session, pdfID)
	if brought.Error != nil || protocol.Deref(brought.Path) == "" {
		t.Fatalf("retried outpost chat_file_bring = %+v (error %q)", brought, protocol.Deref(brought.Error))
	}
	outpostPath := *brought.Path
	if !strings.HasPrefix(outpostPath, pair.Outpost.Dir) || filepath.Base(outpostPath) != "outpost-report.pdf" {
		t.Fatalf("brought path = %q, want under outpost dir %q named outpost-report.pdf", outpostPath, pair.Outpost.Dir)
	}
	if got, err := os.ReadFile(outpostPath); err != nil || !bytes.Equal(got, pdfBytes) {
		t.Fatalf("outpost brought PDF = %d bytes (%v), want %d", len(got), err, len(pdfBytes))
	}

	retried := phone.bringChatFile(session, pdfID)
	if retried.Error != nil || protocol.Deref(retried.Path) != outpostPath {
		t.Fatalf("second outpost chat_file_bring = %+v (error %q), want %q", retried, protocol.Deref(retried.Error), outpostPath)
	}
	if discarded := phone.discardAttachment(pdfID); discarded.Error != nil {
		t.Fatalf("discard after outpost bring failed: %s", *discarded.Error)
	}
	homeMatches, err := filepath.Glob(filepath.Join(pair.Home.Dir, "attachments", "*", pdfID+"*"))
	if err != nil || len(homeMatches) != 0 {
		t.Fatalf("temporary home upload left after discard: %v (%v)", homeMatches, err)
	}
	if got, err := os.ReadFile(outpostPath); err != nil || !bytes.Equal(got, pdfBytes) {
		t.Fatalf("outpost brought PDF vanished after home upload discard: %v", err)
	}
}
