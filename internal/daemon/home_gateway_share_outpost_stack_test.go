package daemon_test

import (
	"bytes"
	"encoding/base64"
	"os"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnAgentOnAnOutpostSavesTheFileOfAQuickCaptureOnItsOwnMachine(t *testing.T) {
	home := testworld.NewStack(t)
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitOutpostInSync(pair.App, pair.Host)
	app := home.TrustedApp()
	session := protocol.SessionID(home.Spawn(app, fakeagent.Claude, outpost.Path("shop"), func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) }))
	agent := outpost.LaunchedCarrying(app.Terminal(string(session)))
	awaitClaudeAtItsPrompt(app, string(session))

	capture, file := uuid.NewString(), uuid.NewString()
	drawing := testworld.NoisePNG(t, 1, 400, 300)
	if _, err := app.Attachment(protocol.AttachmentPutMessage{Cmd: protocol.CmdAttachmentPut, Owner: ownedBy(capture), AttachmentID: file, Name: "Sketch.png", DataBase64: base64.StdEncoding.EncodeToString(drawing), Final: true}); err != nil {
		t.Fatal(err)
	}
	if _, err := app.QuickCapture(protocol.QuickCaptureSendMessage{Cmd: protocol.CmdQuickCaptureSend, CaptureID: capture, Mailbox: protocol.QuickCaptureMailbox{Kind: protocol.QuickCaptureMailboxKindSession, SessionID: &session}, Content: "Build this.", AttachmentIds: []string{file}}); err != nil {
		t.Fatal(err)
	}
	for told := agent.Prompted(); !strings.Contains(told, "attn agent attachment "+file+" --out <path>"); told = agent.Prompted() {
		agent.Reply("Read. <!-- attn:state=idle -->")
	}
	saved := outpost.Path("shop", "sketch.png")
	var said string
	if err := outpost.Client().RunCommand("agent attachment", session, map[string]any{"attachment": file, "out": saved}, &said); err != nil {
		t.Fatalf("the agent saves the file on its machine: %v", err)
	}
	if got, err := os.ReadFile(saved); err != nil || !bytes.Equal(got, drawing) {
		t.Fatalf("the agent saved %d bytes, %v; want the %d sent", len(got), err, len(drawing))
	}
}
