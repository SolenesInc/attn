package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestGoingBackInAChatIsRefusedByItsSettingsNameWhileThatIsOff(t *testing.T) {
	fake := chatFakes()[0]
	w := newWorld(t, fake.harness)
	app := w.App()
	session := protocol.SessionID(fake.idle(t, w, app))
	for request, message := range map[string]any{
		"back-1":  protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "back-1", SessionID: session, Text: "another way", BackTo: protocol.Ptr(1)},
		"bring-1": protocol.ChatBringBackMessage{Cmd: protocol.CmdChatBringBack, RequestID: "bring-1", SessionID: session, GoBack: 1},
	} {
		if r := talkToChat(app, request, message); r.Success || !strings.Contains(protocol.Deref(r.Error), "chat_go_back_enabled") {
			t.Errorf("%s with the setting off answered %+v, want a refusal that names chat_go_back_enabled", request, r)
		}
	}
}
