package daemon

import (
	"fmt"
	"testing"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/prompttest"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/transcript"
)

func TestLegacyPromptCompatibility(t *testing.T) {
	out := map[string]string{
		"new-session": prompts.RenderText("crew", "new-session", prompts.Values{}), "successor": prompts.RenderText("crew", "successor", prompts.Values{}), "close-requested": prompts.RenderText("crew", "close-requested", prompts.Values{}),
		"heartbeat": crewHeartbeatPrompt(), "close-away": prompts.RenderText("crew", "close-away", prompts.Values{}),
	}
	for _, body := range []string{"", " Brief λ {{literal}}\nnext line "} {
		for _, seed := range []string{"", "s-example"} {
			out["delegation/"+body+"/"+seed] = prompts.RenderText("delegation", "opening", prompts.Values{"seed_id": seed, "seed_title": "Review the queue change"})
			for _, review := range []bool{false, true} {
				for _, pr := range []*automation.PullRequestInput{nil, {Number: 12, URL: "https://example.org/review/12", HeadSHA: "abc"}} {
					out[fmt.Sprintf("automation/%s/%s/%t/%t", body, seed, review, pr != nil)] = automationSessionPrompt(body, "/tmp/input", seed, "Review the queue change", "", "Daily \"review\"", pr, review, false, false)
				}
			}
		}
	}
	out["delegation/checks"] = prompts.RenderText("delegation", "opening", prompts.Values{"seed_id": "s-example", "seed_title": "Review the queue change", "check_ids": "C3 and the plot's shared C1"})
	out["automation/checks"] = automationSessionPrompt("", "/tmp/input", "s-example", "Review the queue change", "C1", "Daily \"review\"", nil, false, false, false)
	for mask := 0; mask < 16; mask++ {
		s := transcript.ConversationSlice{}
		if mask&1 != 0 {
			s.Brief = "Brief {{literal}}"
		}
		if mask&2 != 0 {
			s.Rescoping = []string{"Scope λ", "Scope two"}
		}
		if mask&4 != 0 {
			s.Summary = "Summary"
		}
		if mask&8 != 0 {
			s.AgentTurns = []string{"Status one", "Status two"}
		}
		out[fmt.Sprint("title/", mask)] = sessionTitleInstructions() + "\n\n" + prompts.RenderText("session-title", "generate", prompts.Values{"conversation": s.Render()})
	}
	out["inbox-notification"] = inboxRingText(false)
	for _, kind := range []string{"comment", "global", "deletion"} {
		for mask := 0; mask < 8; mask++ {
			a := protocol.MarkdownAnnotation{ID: "a", Type: kind, Anchor: mdAnchor(2, 4, 0, "quote λ\n{{literal}}"), Text: protocol.Ptr("comment")}
			if mask&1 != 0 {
				a.QuickLabelID = protocol.Ptr("verify")
				a.QuickLabelText = protocol.Ptr("Verify this")
			}
			if mask&2 != 0 {
				a.QuickLabelTip = protocol.Ptr("tip")
			}
			out[fmt.Sprintf("markdown/%s/%d", kind, mask)] = formatMarkdownAnnotationPayload(fileAnnotationSource("/tmp/doc.md"), "", []protocol.MarkdownAnnotation{a}, map[string]bool{"a": mask&4 != 0})
		}
	}

	out["chief/assignment"] = chiefSeedAssignmentPrompt("s-example")
	for _, body := range []string{"", " Task λ {{literal}} "} {
		for _, handoff := range []string{"", " Next {{literal}} "} {
			out["handover/"+body+"/"+handoff] = prompts.RenderText("delegation", "handover", prompts.Values{"seed_id": "s-example", "seed_title": "Review the queue change"})
			out["handover/"+body+"/"+handoff+"/checks"] = prompts.RenderText("delegation", "handover", prompts.Values{"seed_id": "s-example", "seed_title": "Review the queue change", "check_ids": "C3, C4 and the plot's shared C1"})
		}
	}
	out["garden-update"] = mailboxItemContent(store.InboxDelivery{Item: store.InboxItem{Item: inbox.Item{Kind: inbox.SeedUpdate, Source: "s-example", Hint: "note"}}}, false)
	out["garden-update/since"] = mailboxItemContent(store.InboxDelivery{Item: store.InboxItem{Item: inbox.Item{Kind: inbox.SeedUpdate, Source: "s-example", Hint: "note"}, AfterSeq: 2711491}}, false)
	for _, event := range []string{"peer-message", "peer-message-steer", "peer-message-interrupt"} {
		out[event] = peerMessageText(event, protocol.PartyView{Name: "Builder λ"}, "ab12", "Ship it {{literal}}\nnext line")
	}
	out["tender-resume"] = prompts.RenderText("session", "tender-resume", prompts.Values{"seed_id": "s-example", "seed_title": "Review the queue change", "note": "Merge once approved {{literal}}"})
	out["delegation/brief"] = prompts.RenderText("delegation", "brief", prompts.Values{"seed_id": "s-example", "seed_title": "Review the queue change"})
	out["delegation/brief/checks"] = prompts.RenderText("delegation", "brief", prompts.Values{"seed_id": "s-example", "seed_title": "Review the queue change", "check_ids": "C3 and the plot's shared C1"})
	out["wait-request"] = prompts.RenderText("session", "wait-request", prompts.Values{"until": "2026-11-26T09:00:00+01:00"})
	out["authorization-update"] = prompts.RenderText("delegation", "authorization-update", prompts.Values{"seed_id": "s-example", "seed_title": "Review the queue change", "authorization": "Push to main {{literal}}", "previous": "Ask first", "set_by": "Builder"})
	out["authorization-cleared"] = prompts.RenderText("delegation", "authorization-cleared", prompts.Values{"seed_id": "s-example", "seed_title": "Review the queue change", "previous": "Push to main", "set_by": ""})
	prompttest.Equal(t, "daemon", out)
}
