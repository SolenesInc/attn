package cloudlink

import (
	"crypto/ecdh"
	"crypto/rand"
	"encoding/base64"
	"testing"
)

func apnsAlertPayload(ciphertext string) string {
	return `{"aps":{"alert":{"title":"attn","body":"An agent is waiting"},"mutable-content":1,"sound":"default"},"attn":"` + ciphertext + `"}`
}

func TestMaxPushPlaintextBytesFitsAPNsAndFCMUnderBothSealings(t *testing.T) {
	key, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	pub := key.PublicKey().Bytes()
	pushKey := NewPushKey()
	sealings := []struct {
		name string
		seal func([]byte) ([]byte, error)
	}{
		{"push key", pushKey.Seal},
		{"HPKE", func(plaintext []byte) ([]byte, error) { return SealPush(pub, plaintext) }},
	}
	for _, sealing := range sealings {
		sealed, err := sealing.seal(make([]byte, MaxPushPlaintextBytes))
		if err != nil {
			t.Fatalf("%s at budget: %v", sealing.name, err)
		}
		encoded := base64.RawURLEncoding.EncodeToString(sealed)
		if got := len(apnsAlertPayload(encoded)); got > 4096 {
			t.Fatalf("%s: APNs payload at MaxPushPlaintextBytes = %d bytes, want <= 4096", sealing.name, got)
		}
		if got := len("attn") + len(encoded); got > 4096 {
			t.Fatalf("%s: FCM data payload at MaxPushPlaintextBytes = %d bytes, want <= 4096", sealing.name, got)
		}
	}

	over, err := SealPush(pub, make([]byte, MaxPushPlaintextBytes+1))
	if err != nil {
		t.Fatalf("SealPush over budget: %v", err)
	}
	if got := len(apnsAlertPayload(base64.RawURLEncoding.EncodeToString(over))); got <= 4096 {
		t.Fatalf("HPKE: APNs payload at MaxPushPlaintextBytes+1 = %d bytes, want > 4096 so MaxPushPlaintextBytes stays tight", got)
	}
}
