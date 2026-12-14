package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAPluginInboxRetryKeepsTheExactInputAcrossLostRepliesAndRestartWithoutPTYFallback(t *testing.T) {
	for _, restart := range []bool{false, true} {
		t.Run(map[bool]string{false: "plugin-reconnect", true: "daemon-restart"}[restart], func(t *testing.T) {
			s := testworld.NewStack(t)
			s.Start()
			app := s.TrustedApp()
			caps := map[string]bool{"state_reporting": true, "message_delivery": true, "attributed_input": true}
			driver := dialDriverAt(t, s.DialUnix, "independent-plugin")
			driver.register("independent", caps)
			awaitDriverAvailable(app, "independent")
			session := s.Spawn(app, "independent", s.Path("shop"))
			run := driver.launched()
			awaitingInput(t, app, driver, session, run)
			reportDriverConversation(driver, run, 2, "native-conversation")
			mailbox := protocol.QuickCaptureMailbox{Kind: protocol.QuickCaptureMailboxKindSession, SessionID: protocol.Ptr(protocol.SessionID(session))}
			request := protocol.SessionAnnotationsSubmitMessage{Cmd: protocol.CmdSessionAnnotationsSubmit, RequestID: "surviving-input", SessionID: protocol.SessionID(session), Text: "check the rounding"}
			submit := func() protocol.SessionAnnotationsSubmitResultMessage {
				app.Send(request)
				return feedbackResult(app, request.RequestID)
			}
			first := sendQuickCapture(t, app, mailbox, "first user input")
			var original deliveredMessage
			driver.asked("driver.deliver_message", &original)
			if original.Voice != "user" {
				t.Fatalf("typed user ring voice=%q", original.Voice)
			}
			if restart {
				s.Stop()
				s.Start()
				app = s.TrustedApp()
			} else {
				observer := s.App()
				awaitTerminalOffered(observer, "independent")
				mark := observer.EventCount()
				driver.hangUp()
				testworld.AwaitSince(observer, mark, protocol.EventHarnessCatalog, func(m protocol.HarnessCatalogMessage) bool {
					_, ok := testworld.FindHarness(m.Harnesses, "independent")
					return !ok
				})
			}
			if got := submit(); got.Success {
				t.Fatalf("a direct run whose plugin is away accepted an annotation: %+v", got)
			}
			screenLacks(t, app, session, request.Text)
			second := sendQuickCapture(t, app, mailbox, "second user input")
			driver = dialDriverAt(t, s.DialUnix, "independent-plugin")
			driver.register("independent", caps)
			var retry deliveredMessage
			held := driver.asked("driver.deliver_message", &retry)
			if retry != original {
				t.Fatalf("ambiguous retry changed input:\noriginal=%+v\nretry=%+v", original, retry)
			}
			if strings.Contains(retry.Text, "second user input") {
				t.Fatal("new mail changed the ambiguous payload")
			}
			driver.answer(held, map[string]bool{"ok": true})
			testworld.Await(app, protocol.EventQuickCaptureRead, func(m protocol.QuickCaptureReadMessage) bool { return m.CaptureID == first.CaptureID })
			var next deliveredMessage
			held = driver.asked("driver.deliver_message", &next)
			if next.InputID == original.InputID || !strings.Contains(next.Text, "second user input") || strings.Contains(next.Text, "first user input") {
				t.Fatalf("next input=%+v", next)
			}
			driver.answer(held, map[string]bool{"ok": true})
			testworld.Await(app, protocol.EventQuickCaptureRead, func(m protocol.QuickCaptureReadMessage) bool { return m.CaptureID == second.CaptureID })
			screenLacks(t, app, session, "first user input")
			screenLacks(t, app, session, "second user input")
			app.Send(request)
			var annotation deliveredMessage
			driver.answer(driver.asked("driver.deliver_message", &annotation), map[string]bool{"ok": true})
			if got := feedbackResult(app, request.RequestID); !got.Success {
				t.Fatalf("the annotation resubmitted after the plugin returned = %+v", got)
			}
			if annotation.RunID != run.RunID {
				t.Fatalf("the resubmitted annotation went to run %s, want the original run %s", annotation.RunID, run.RunID)
			}
			if got := submit(); !got.Success {
				t.Fatalf("a duplicate annotation submit = %+v", got)
			}
			screenLacks(t, app, session, request.Text)
			if len(driver.requests) != 0 {
				t.Fatal("the duplicate annotation submit was delivered again")
			}
			t.Logf("restart=%v original/retry input=%s run=%s conversation=%s; later input=%s; annotation input=%s once; same original payload and zero PTY input", restart, original.InputID, original.RunID, original.ConversationID, next.InputID, annotation.InputID)
		})
	}
}
