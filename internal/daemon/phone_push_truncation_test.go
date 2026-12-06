package daemon

import (
	"crypto/ecdh"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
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

func TestFitPhonePushNoteAlwaysFitsAPNsAndMarksTruncatedAccurately(t *testing.T) {
	key, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	pub := key.PublicKey().Bytes()
	kinds := []string{phonePushWaiting, phonePushAsk, phonePushNeedsApproval, phonePushRunFailed}

	rapid.Check(t, func(t *rapid.T) {
		kind := rapid.SampledFrom(kinds).Draw(t, "kind")
		sessionID := rapid.StringMatching(`[a-zA-Z0-9_-]{1,64}`).Draw(t, "session_id")
		askID := ""
		id := "s:" + sessionID
		if kind == phonePushAsk {
			askID = rapid.StringMatching(`a-[a-z0-9]{6}`).Draw(t, "ask_id")
			id = "a:" + askID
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
		}

		unfitted, err := json.Marshal(note)
		if err != nil {
			t.Fatalf("marshaling unfitted note: %v", err)
		}
		overBudget := len(unfitted) > cloudlink.MaxPushPlaintextBytes

		fittedRaw, err := fitPhonePushNote(note, cloudlink.MaxPushPlaintextBytes)
		if err != nil {
			t.Fatalf("fitPhonePushNote failed for valid core IDs: %v", err)
		}
		if len(fittedRaw) > cloudlink.MaxPushPlaintextBytes {
			t.Fatalf("fitted plaintext = %d bytes, want <= %d", len(fittedRaw), cloudlink.MaxPushPlaintextBytes)
		}

		sealed, err := cloudlink.SealPush(pub, fittedRaw)
		if err != nil {
			t.Fatalf("SealPush: %v", err)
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
		if got.Truncated != overBudget {
			t.Fatalf("truncated = %v, want %v (unfitted=%d, fitted=%d)", got.Truncated, overBudget, len(unfitted), len(fittedRaw))
		}
		if !overBudget {
			if got != note {
				t.Fatalf("under-budget note was modified: got %+v, want %+v", got, note)
			}
			return
		}

		if got.V != note.V || got.Type != note.Type || got.ID != note.ID || got.Time != note.Time ||
			got.HomeID != note.HomeID || got.ProfileID != note.ProfileID || got.SessionID != note.SessionID ||
			got.Kind != note.Kind || got.AskID != note.AskID {
			t.Fatalf("core envelope fields changed: got %+v, want ids from %+v", got, note)
		}
		for _, field := range []struct{ name, got, orig string }{
			{"text", got.Text, note.Text},
			{"title", got.Title, note.Title},
			{"home_name", got.HomeName, note.HomeName},
			{"profile_name", got.ProfileName, note.ProfileName},
		} {
			if !utf8.ValidString(field.got) {
				t.Fatalf("%s is not valid UTF-8: %q", field.name, field.got)
			}
			if field.got == "…" && field.orig != "…" {
				t.Fatalf("%s was trimmed to a bare ellipsis", field.name)
			}
		}
		if kind == phonePushWaiting && note.Text != "" {
			if got.Text != "" {
				t.Fatalf("waiting note over budget kept text %q, want waiting text dropped", got.Text)
			}
			withoutWaitingText := note
			withoutWaitingText.Text = ""
			withoutWaitingText.Truncated = true
			if raw, _ := json.Marshal(withoutWaitingText); len(raw) <= cloudlink.MaxPushPlaintextBytes {
				if got.Title != note.Title || got.HomeName != note.HomeName || got.ProfileName != note.ProfileName {
					t.Fatalf("dropping waiting text fit in %d bytes, but names were modified", len(raw))
				}
			}
		}
		if kind != phonePushWaiting && note.Text != "" {
			withoutText := note
			withoutText.Text = ""
			withoutText.Truncated = true
			if base, _ := json.Marshal(withoutText); len(base) <= cloudlink.MaxPushPlaintextBytes {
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

func TestFitPhonePushNoteHandlesInvalidUTF8AndTightCoreBudgets(t *testing.T) {
	key, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	pub := key.PublicKey().Bytes()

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
		}
		fittedRaw, err := fitPhonePushNote(note, cloudlink.MaxPushPlaintextBytes)
		if err != nil {
			t.Fatalf("fitPhonePushNote: %v", err)
		}
		if len(fittedRaw) > cloudlink.MaxPushPlaintextBytes {
			t.Fatalf("fitted plaintext = %d bytes, want <= %d", len(fittedRaw), cloudlink.MaxPushPlaintextBytes)
		}
		sealed, err := cloudlink.SealPush(pub, fittedRaw)
		if err != nil {
			t.Fatalf("SealPush: %v", err)
		}
		if apnsLen := len(apnsAlertPayloadForTest(base64.RawURLEncoding.EncodeToString(sealed))); apnsLen > 4096 {
			t.Fatalf("APNs payload = %d bytes, want <= 4096", apnsLen)
		}
	})
}
