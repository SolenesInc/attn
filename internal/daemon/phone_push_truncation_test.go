package daemon

import (
	"encoding/base64"
	"encoding/json"
	"reflect"
	"strings"
	"testing"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/cloudlink"
	"pgregory.net/rapid"
)

func apnsAlertPayloadForTest(ciphertext string) string {
	return `{"aps":{"alert":{"title":"attn","body":"An agent is waiting"},"mutable-content":1,"sound":"default"},"attn":"` + ciphertext + `"}`
}

func drawTrickyString(t *rapid.T, label string, maxParts int) string {
	parts := []string{
		"a", "hello world", " ", "\t", "\n", "\r",
		`"`, `\`, "<", ">", "&",
		"\x00", "\x08", "\x0c", "\x1f", "\u2028", "\u2029",
		"日本語", "中文测试", "🔥", "👨‍👩‍👧‍👦", "…", "\ufffd",
	}
	n := rapid.IntRange(0, maxParts).Draw(t, label+".len")
	var b strings.Builder
	for range n {
		switch rapid.IntRange(0, 4).Draw(t, label+".pick") {
		case 0:
			b.WriteString(rapid.SampledFrom(parts).Draw(t, label+".part"))
		case 1:
			piece := rapid.SampledFrom(parts).Draw(t, label+".repeatPart")
			count := rapid.IntRange(1, 40).Draw(t, label+".repeatCount")
			b.WriteString(strings.Repeat(piece, count))
		default:
			b.WriteString(rapid.String().Draw(t, label+".utf8"))
		}
	}
	return b.String()
}

func drawAskMeta(t *rapid.T) (*phonePushAskMeta, bool) {
	if !rapid.Bool().Draw(t, "ask.present") {
		return nil, false
	}
	qCount := rapid.IntRange(0, 4).Draw(t, "ask.question_count")
	meta := &phonePushAskMeta{QuestionCount: qCount}
	if qCount != 1 {
		return meta, false
	}
	qKind := rapid.SampledFrom([]string{"one", "text", "any", "number", "file"}).Draw(t, "ask.question_kind")
	meta.QuestionKey = rapid.StringMatching(`[a-z][a-z0-9_-]{0,16}`).Draw(t, "ask.question_key")
	meta.QuestionKind = qKind
	meta.Prompt = drawTrickyString(t, "ask.prompt", 35)
	if qKind == "one" || qKind == "any" {
		choiceCount := rapid.IntRange(1, 4).Draw(t, "ask.choices.len")
		meta.Choices = make([]phonePushAskChoice, 0, choiceCount)
		for range choiceCount {
			label := drawTrickyString(t, "ask.choice.label", 8)
			if label == "" {
				label = "Option"
			}
			var desc string
			if rapid.Bool().Draw(t, "ask.choice.has_desc") {
				desc = drawTrickyString(t, "ask.choice.desc", 15)
			}
			meta.Choices = append(meta.Choices, phonePushAskChoice{Label: label, Description: desc})
		}
		if rapid.Bool().Draw(t, "ask.has_recommended") {
			meta.Recommended = meta.Choices[0].Label
		}
	} else if qKind == "text" && rapid.Bool().Draw(t, "ask.text_has_recommended") {
		meta.Recommended = drawTrickyString(t, "ask.recommended", 10)
	}
	inline := (qKind == "text" || (qKind == "one" && len(meta.Choices) <= phonePushInlineMaxChoices)) &&
		rapid.Bool().Draw(t, "ask.inline_reply")
	meta.InlineReply = inline
	return meta, inline
}

func TestFitPhonePushNoteAlwaysFitsAPNsAndMarksTruncatedAccurately(t *testing.T) {
	pushKey := cloudlink.NewPushKey()
	kinds := []string{phonePushWaiting, phonePushAsk, phonePushNeedsApproval, phonePushRunFailed}

	rapid.Check(t, func(t *rapid.T) {
		kind := rapid.SampledFrom(kinds).Draw(t, "kind")
		sessionID := rapid.StringMatching(`[a-zA-Z0-9_-]{1,64}`).Draw(t, "session_id")
		askID := ""
		id := "s:" + sessionID
		var askMeta *phonePushAskMeta
		var inlineReply bool
		switch kind {
		case phonePushAsk:
			askID = rapid.StringMatching(`a-[a-z0-9]{6}`).Draw(t, "ask_id")
			id = "a:" + askID
			askMeta, inlineReply = drawAskMeta(t)
		case phonePushWaiting:
			inlineReply = rapid.Bool().Draw(t, "waiting.inline_reply")
		}
		note := phonePushNote{
			V:           1,
			Type:        phonePushTypeNote,
			ID:          id,
			Time:        rapid.Int64Range(1, 9_000_000_000_000).Draw(t, "time"),
			HomeID:      rapid.StringMatching(`[a-z0-9]{26}`).Draw(t, "home_id"),
			HomeName:    drawTrickyString(t, "home_name", 25),
			ProfileID:   rapid.StringMatching(`profile-[a-z0-9]{1,32}`).Draw(t, "profile_id"),
			ProfileName: drawTrickyString(t, "profile_name", 25),
			SessionID:   sessionID,
			Title:       drawTrickyString(t, "title", 40),
			Kind:        kind,
			Text:        drawTrickyString(t, "text", 60),
			AskID:       askID,
			Ask:         askMeta,
			InlineReply: inlineReply,
		}
		snapshot := clonePhonePushAsk(note)

		unfitted, err := json.Marshal(note)
		if err != nil {
			t.Fatalf("marshaling unfitted note: %v", err)
		}
		overBudget := len(unfitted) > cloudlink.MaxPushPlaintextBytes

		fittedRaw, fittedTruncated, fittedInlineReply, err := fitPhonePushNote(note, cloudlink.MaxPushPlaintextBytes)
		if err != nil {
			t.Fatalf("fitPhonePushNote failed for valid core IDs: %v", err)
		}
		if !reflect.DeepEqual(note, snapshot) {
			t.Fatalf("fitPhonePushNote mutated caller's note")
		}
		if len(fittedRaw) > cloudlink.MaxPushPlaintextBytes {
			t.Fatalf("fitted plaintext = %d bytes, want <= %d", len(fittedRaw), cloudlink.MaxPushPlaintextBytes)
		}

		sealed, err := pushKey.Seal(fittedRaw)
		if err != nil {
			t.Fatalf("sealing: %v", err)
		}
		encoded := base64.RawURLEncoding.EncodeToString(sealed)
		if apnsLen := len(apnsAlertPayloadForTest(encoded)); apnsLen > 4096 {
			t.Fatalf("APNs payload = %d bytes, want <= 4096 (plaintext=%d)", apnsLen, len(fittedRaw))
		}
		if fcmLen := len("attn") + len(encoded); fcmLen > 4096 {
			t.Fatalf("FCM data payload = %d bytes, want <= 4096 (plaintext=%d)", fcmLen, len(fittedRaw))
		}

		var got phonePushNote
		if err := json.Unmarshal(fittedRaw, &got); err != nil {
			t.Fatalf("unmarshaling fitted note: %v", err)
		}
		if fittedTruncated != got.Truncated || fittedInlineReply != phonePushHasInlineReply(got) {
			t.Fatalf("fitPhonePushNote metadata = (truncated=%t, inline_reply=%t), want (%t, %t)", fittedTruncated, fittedInlineReply, got.Truncated, phonePushHasInlineReply(got))
		}
		if got.Truncated != overBudget {
			t.Fatalf("truncated = %v, want %v (unfitted=%d, fitted=%d)", got.Truncated, overBudget, len(unfitted), len(fittedRaw))
		}
		if !overBudget {
			if !reflect.DeepEqual(got, note) {
				t.Fatalf("under-budget note was modified: got %+v, want %+v", got, note)
			}
			return
		}

		if got.InlineReply || (got.Ask != nil && got.Ask.InlineReply) {
			t.Fatalf("truncated note kept inline_reply: note.InlineReply=%v ask=%+v", got.InlineReply, got.Ask)
		}
		if got.V != note.V || got.Type != note.Type || got.ID != note.ID || got.Time != note.Time ||
			got.HomeID != note.HomeID || got.ProfileID != note.ProfileID || got.SessionID != note.SessionID ||
			got.Kind != note.Kind || got.AskID != note.AskID {
			t.Fatalf("core envelope fields changed: got %+v, want ids from %+v", got, note)
		}
		fields := []struct{ name, got, orig string }{
			{"text", got.Text, note.Text},
			{"title", got.Title, note.Title},
			{"home_name", got.HomeName, note.HomeName},
			{"profile_name", got.ProfileName, note.ProfileName},
		}
		if got.Ask != nil && note.Ask != nil {
			fields = append(fields, struct{ name, got, orig string }{"ask.prompt", got.Ask.Prompt, note.Ask.Prompt})
		}
		for _, field := range fields {
			if !utf8.ValidString(field.got) {
				t.Fatalf("%s is not valid UTF-8: %q", field.name, field.got)
			}
			if field.got == "…" && field.orig != "…" {
				t.Fatalf("%s was trimmed to a bare ellipsis", field.name)
			}
		}

		// Step 1: dropping inline_reply alone fits -> everything else stays untouched.
		step1 := clonePhonePushAsk(note)
		step1.Truncated = true
		if clearPhonePushInlineReply(&step1) {
			if raw, _ := json.Marshal(step1); len(raw) <= cloudlink.MaxPushPlaintextBytes {
				if !reflect.DeepEqual(got, step1) {
					t.Fatalf("dropping inline_reply fit in %d bytes, but extra fields changed", len(raw))
				}
				return
			}
		}

		// Step 2: dropping ask choice descriptions fits -> prompt, choice labels, text, and names stay untouched.
		step2 := clonePhonePushAsk(step1)
		if step2.Ask != nil {
			for i := range step2.Ask.Choices {
				step2.Ask.Choices[i].Description = ""
			}
			if raw, _ := json.Marshal(step2); len(raw) <= cloudlink.MaxPushPlaintextBytes {
				if !reflect.DeepEqual(got, step2) {
					t.Fatalf("dropping ask.choices[].description fit in %d bytes, but extra fields changed", len(raw))
				}
				return
			}
		}

		// Step 3: dropping waiting text.
		if kind == phonePushWaiting && note.Text != "" {
			if got.Text != "" {
				t.Fatalf("waiting note over budget kept text %q, want waiting text dropped", got.Text)
			}
			step3 := clonePhonePushAsk(step2)
			step3.Text = ""
			if raw, _ := json.Marshal(step3); len(raw) <= cloudlink.MaxPushPlaintextBytes {
				if got.Title != note.Title || got.HomeName != note.HomeName || got.ProfileName != note.ProfileName {
					t.Fatalf("dropping waiting text fit in %d bytes, but names were modified", len(raw))
				}
			}
			return
		}

		// Step 4: ask prompt trimmed before dropping choices; dropping choices keeps question_count.
		step4 := clonePhonePushAsk(step2)
		if step4.Ask != nil {
			step4.Ask.Prompt = ""
			if raw, _ := json.Marshal(step4); len(raw) <= cloudlink.MaxPushPlaintextBytes {
				if got.Ask == nil || !reflect.DeepEqual(got.Ask.Choices, step2.Ask.Choices) || got.Text != note.Text {
					t.Fatalf("trimming ask.prompt fit without dropping choices or text (base=%d)", len(raw))
				}
				if got.Ask.Prompt != "" && !strings.HasSuffix(got.Ask.Prompt, "…") {
					t.Fatalf("trimmed ask.prompt %q does not end with ellipsis", got.Ask.Prompt)
				}
				return
			}
			step4.Ask.Choices = nil
			step4.Ask.Recommended = ""
			if raw, _ := json.Marshal(step4); len(raw) <= cloudlink.MaxPushPlaintextBytes {
				if got.Ask == nil || got.Ask.QuestionCount != note.Ask.QuestionCount || got.Text != note.Text {
					t.Fatalf("dropping ask.choices fit in %d bytes, want question_count=%d and text kept", len(raw), note.Ask.QuestionCount)
				}
				return
			}
		}

		// Step 5: non-waiting text trimmed before touching names.
		if note.Text != "" {
			step5 := clonePhonePushAsk(step4)
			step5.Text = ""
			if base, _ := json.Marshal(step5); len(base) <= cloudlink.MaxPushPlaintextBytes {
				if got.Title != note.Title || got.HomeName != note.HomeName || got.ProfileName != note.ProfileName {
					t.Fatalf("trimming %s text fit without touching names (base=%d), but names were modified", kind, len(base))
				}
				if got.Text != "" && !strings.HasSuffix(got.Text, "…") {
					t.Fatalf("trimmed %s text %q does not end with ellipsis", kind, got.Text)
				}
			}
		}
	})
}

func TestFitPhonePushNotePriorityBoundaries(t *testing.T) {
	baseAsk := func() phonePushNote {
		return phonePushNote{
			V:           1,
			Type:        phonePushTypeNote,
			ID:          "a:a-abc123",
			Time:        1793600000000,
			HomeID:      strings.Repeat("h", 26),
			HomeName:    "Mac",
			ProfileID:   "profile-1",
			ProfileName: "personal",
			SessionID:   "s-1",
			Title:       "Fix auth",
			Kind:        phonePushAsk,
			Text:        "Which cache store should we use?",
			AskID:       "a-abc123",
			InlineReply: true,
			Ask: &phonePushAskMeta{
				QuestionKey:   "q1",
				QuestionKind:  "one",
				Prompt:        "Which cache store should we use for session tokens?",
				Choices:       []phonePushAskChoice{{Label: "Postgres", Description: "Reuse the primary database"}, {Label: "Redis", Description: "Separate in-memory cache"}},
				Recommended:   "Postgres",
				QuestionCount: 1,
				InlineReply:   true,
			},
		}
	}

	t.Run("step 1 drops inline_reply first when that alone fits", func(t *testing.T) {
		note := baseAsk()
		full, _ := json.Marshal(note)
		// Dropping both inline_reply fields saves 40 B while adding truncated:true costs 17 B (net -23 B).
		fittedRaw, truncated, inlineReply, err := fitPhonePushNote(note, len(full)-10)
		if err != nil {
			t.Fatal(err)
		}
		if !truncated || inlineReply {
			t.Fatalf("metadata = (truncated=%t, inline_reply=%t), want (true, false)", truncated, inlineReply)
		}
		var got phonePushNote
		if err := json.Unmarshal(fittedRaw, &got); err != nil {
			t.Fatal(err)
		}
		if !got.Truncated || got.InlineReply || got.Ask == nil || got.Ask.InlineReply {
			t.Fatalf("got %+v (ask=%+v), want truncated=true and both inline_reply=false", got, got.Ask)
		}
		if got.Ask.Choices[0].Description != "Reuse the primary database" || got.Ask.Prompt != note.Ask.Prompt || got.Text != note.Text {
			t.Fatalf("step 1 modified fields beyond inline_reply: %+v", got.Ask)
		}
	})

	t.Run("pre-marked truncated note never retains inline_reply", func(t *testing.T) {
		note := baseAsk()
		note.Truncated = true
		fittedRaw, truncated, inlineReply, err := fitPhonePushNote(note, cloudlink.MaxPushPlaintextBytes)
		if err != nil {
			t.Fatal(err)
		}
		if !truncated || inlineReply {
			t.Fatalf("metadata = (truncated=%t, inline_reply=%t), want (true, false)", truncated, inlineReply)
		}
		var got phonePushNote
		if err := json.Unmarshal(fittedRaw, &got); err != nil {
			t.Fatal(err)
		}
		if !got.Truncated || got.InlineReply || got.Ask == nil || got.Ask.InlineReply {
			t.Fatalf("got %+v (ask=%+v), want inline_reply stripped when truncated=true", got, got.Ask)
		}
	})

	t.Run("step 4 trims omitempty ask.prompt to exact byte budget before dropping choices", func(t *testing.T) {
		note := baseAsk()
		note.InlineReply = false
		note.Ask.InlineReply = false
		note.Ask.Choices[0].Description = ""
		note.Ask.Choices[1].Description = ""
		note.Ask.Prompt = strings.Repeat("p", 200)
		withoutPrompt := clonePhonePushAsk(note)
		withoutPrompt.Truncated = true
		withoutPrompt.Ask.Prompt = "p"
		oneCharRaw, _ := json.Marshal(withoutPrompt)
		// Budget permits exactly 20 JSON bytes of ask.prompt (17 'p' + 3-byte ellipsis).
		budget := len(oneCharRaw) - 1 + 20
		fittedRaw, _, _, err := fitPhonePushNote(note, budget)
		if err != nil {
			t.Fatal(err)
		}
		if len(fittedRaw) != budget {
			t.Fatalf("fitted length = %d, want exact budget %d", len(fittedRaw), budget)
		}
		var got phonePushNote
		if err := json.Unmarshal(fittedRaw, &got); err != nil {
			t.Fatal(err)
		}
		if got.Ask == nil || len(got.Ask.Choices) != 2 || got.Ask.Prompt != strings.Repeat("p", 17)+"…" {
			t.Fatalf("got ask = %+v, want trimmed prompt with both choices preserved", got.Ask)
		}
	})

	t.Run("step 6 hard floor strips ask and text while keeping core ids", func(t *testing.T) {
		note := baseAsk()
		note.Title = strings.Repeat("t", 1200)
		note.HomeName = strings.Repeat("h", 1200)
		note.ProfileName = strings.Repeat("p", 1200)
		fittedRaw, truncated, inlineReply, err := fitPhonePushNote(note, cloudlink.MaxPushPlaintextBytes)
		if err != nil {
			t.Fatal(err)
		}
		if !truncated || inlineReply {
			t.Fatalf("metadata = (truncated=%t, inline_reply=%t), want (true, false)", truncated, inlineReply)
		}
		var got phonePushNote
		if err := json.Unmarshal(fittedRaw, &got); err != nil {
			t.Fatal(err)
		}
		if !got.Truncated || got.InlineReply || got.Ask != nil || got.Text != "" || got.AskID != "a-abc123" || got.ID != "a:a-abc123" {
			t.Fatalf("hard floor = %+v, want ask=nil text=\"\" truncated=true inline_reply=false core ids intact", got)
		}
	})
}

func TestFitPhonePushNoteHandlesInvalidUTF8AndTightCoreBudgets(t *testing.T) {
	pushKey := cloudlink.NewPushKey()

	rapid.Check(t, func(t *rapid.T) {
		rawBytes := rapid.SliceOfN(rapid.Byte(), 0, 1500).Draw(t, "raw_bytes")
		titleBytes := rapid.SliceOfN(rapid.Byte(), 0, 1500).Draw(t, "title_bytes")
		sessionLen := rapid.IntRange(1, 1340).Draw(t, "session_len")
		sessionID := strings.Repeat("s", sessionLen)
		note := phonePushNote{
			V:           1,
			Type:        phonePushTypeNote,
			ID:          "s:" + sessionID,
			Time:        1793600000000,
			HomeID:      strings.Repeat("h", 26),
			HomeName:    strings.Repeat("🔥", 200),
			ProfileID:   "profile-1",
			ProfileName: strings.Repeat("<", 200),
			SessionID:   sessionID,
			Title:       string(titleBytes),
			Kind:        phonePushAsk,
			Text:        string(rawBytes),
			AskID:       "a-123456",
			InlineReply: true,
			Ask: &phonePushAskMeta{
				QuestionKey:   "q1",
				QuestionKind:  "one",
				Prompt:        string(rawBytes),
				Choices:       []phonePushAskChoice{{Label: "Yes", Description: string(titleBytes)}, {Label: "No"}},
				Recommended:   "Yes",
				QuestionCount: 1,
				InlineReply:   true,
			},
		}
		fittedRaw, fittedTruncated, fittedInlineReply, err := fitPhonePushNote(note, cloudlink.MaxPushPlaintextBytes)
		if err != nil {
			t.Fatalf("fitPhonePushNote: %v", err)
		}
		if len(fittedRaw) > cloudlink.MaxPushPlaintextBytes {
			t.Fatalf("fitted plaintext = %d bytes, want <= %d", len(fittedRaw), cloudlink.MaxPushPlaintextBytes)
		}
		var got phonePushNote
		if err := json.Unmarshal(fittedRaw, &got); err != nil {
			t.Fatalf("unmarshaling: %v", err)
		}
		if fittedTruncated != got.Truncated || fittedInlineReply != phonePushHasInlineReply(got) {
			t.Fatalf("fitPhonePushNote metadata = (truncated=%t, inline_reply=%t), want (%t, %t)", fittedTruncated, fittedInlineReply, got.Truncated, phonePushHasInlineReply(got))
		}
		if got.Truncated && (got.InlineReply || (got.Ask != nil && got.Ask.InlineReply)) {
			t.Fatalf("truncated note kept inline_reply: %+v", got)
		}
		sealed, err := pushKey.Seal(fittedRaw)
		if err != nil {
			t.Fatalf("sealing: %v", err)
		}
		if apnsLen := len(apnsAlertPayloadForTest(base64.RawURLEncoding.EncodeToString(sealed))); apnsLen > 4096 {
			t.Fatalf("APNs payload = %d bytes, want <= 4096", apnsLen)
		}
	})
}
