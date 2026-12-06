package daemon_test

import (
	"encoding/base64"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/testworld"
)

func askThePhone(t *testing.T, w *world, cli *client.Client, subject string) {
	t.Helper()
	if _, err := cli.AskOpen("reviewer", "", ":::question\n"+subject+"\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path("reviewer")); err != nil {
		t.Fatalf("ask: %v", err)
	}
}

func (p *pushedPhone) expectSealedWith(keyID, subject string) {
	p.t.Helper()
	push, note := p.nextFrame()
	sealed, err := base64.RawURLEncoding.DecodeString(push.Ciphertext)
	if err != nil {
		p.t.Fatal(err)
	}
	if got := base64.RawURLEncoding.EncodeToString(sealed[:8]); got != keyID {
		p.t.Fatalf("the push is sealed under key id %s, want the welcome's %s", got, keyID)
	}
	if note.Kind != "ask" || note.Text != subject {
		p.t.Fatalf("the push is %s %q, want ask %q", note.Kind, note.Text, subject)
	}
}

func TestAHybridPhoneGetsOnePushKeyPerPairingAndItsNotesAreSealedWithIt(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	paired := phone.welcome.PushKey
	if paired == nil {
		t.Fatal("the welcome after a hybrid pairing carries no push key")
	}
	if id, key := len(mustUnb64(t, paired.ID)), len(mustUnb64(t, paired.Key)); id != 8 || key != 32 {
		t.Fatalf("the push key has a %d-byte id and is %d bytes, want 8 and 32", id, key)
	}
	askThePhone(t, w, cli, "Ship the cache?")
	phone.expectSealedWith(paired.ID, "Ship the cache?")

	resumed, err := phone.phone.Dial(phone.qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := resumed.Resume(phone.qr); err != nil {
		t.Fatal(err)
	}
	if again := resumed.Hello().PushKey; again == nil || *again != *paired {
		t.Fatalf("a reconnect's welcome carries push key %+v, want the pairing's %+v", again, paired)
	}

	phone.pair(app, pairHybrid)
	repaired := phone.welcome.PushKey
	if repaired == nil || repaired.ID == paired.ID || repaired.Key == paired.Key {
		t.Fatalf("pairing again gave push key %+v, want a new one in place of %+v", repaired, paired)
	}
	askThePhone(t, w, cli, "Ship the review?")
	phone.expectSealedWith(repaired.ID, "Ship the review?")
}

func TestAClassicalPhoneGetsNoPushKeyAndItsNotesStillOpenWithHPKE(t *testing.T) {
	w, app, cli, phone := phonePushWorldPairing(t, true, true, (*testworld.PhoneSocket).PairClassically)
	setSetting(t, app, "asks_enabled", "true")
	if phone.welcome.PushKey != nil {
		t.Fatal("the welcome over a classical session carries a push key")
	}
	askThePhone(t, w, cli, "Ship the cache?")
	phone.expect("ask", "Ship the cache?")
}

func mustUnb64(t *testing.T, s string) []byte {
	t.Helper()
	b, err := base64.RawURLEncoding.DecodeString(s)
	if err != nil {
		t.Fatal(err)
	}
	return b
}
