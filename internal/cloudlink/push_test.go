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

func TestMaxPushPlaintextBytesFitsAPNsAndFCMExactly(t *testing.T) {
	key, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	pub := key.PublicKey().Bytes()

	sealed, err := SealPush(pub, make([]byte, MaxPushPlaintextBytes))
	if err != nil {
		t.Fatalf("SealPush at budget: %v", err)
	}
	encoded := base64.RawURLEncoding.EncodeToString(sealed)
	if got := len(apnsAlertPayload(encoded)); got > 4096 {
		t.Fatalf("APNs payload at MaxPushPlaintextBytes = %d bytes, want <= 4096", got)
	}
	if got := len("attn") + len(encoded); got > 4096 {
		t.Fatalf("FCM data payload at MaxPushPlaintextBytes = %d bytes, want <= 4096", got)
	}

	over, err := SealPush(pub, make([]byte, MaxPushPlaintextBytes+1))
	if err != nil {
		t.Fatalf("SealPush over budget: %v", err)
	}
	overEncoded := base64.RawURLEncoding.EncodeToString(over)
	if got := len(apnsAlertPayload(overEncoded)); got <= 4096 {
		t.Fatalf("APNs payload at MaxPushPlaintextBytes+1 = %d bytes, want > 4096 so MaxPushPlaintextBytes stays tight", got)
	}
}
