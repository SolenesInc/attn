package cloudlink

import (
	"encoding/base64"
	"testing"
)

func apnsAlertPayload(ciphertext string) string {
	return `{"aps":{"alert":{"title":"attn","body":"An agent is waiting"},"mutable-content":1,"sound":"default"},"attn":"` + ciphertext + `"}`
}

func TestMaxPushPlaintextBytesFitsAPNsAndFCMExactly(t *testing.T) {
	key := NewPushKey()
	sealed, err := key.Seal(make([]byte, MaxPushPlaintextBytes))
	if err != nil {
		t.Fatalf("sealing at budget: %v", err)
	}
	encoded := base64.RawURLEncoding.EncodeToString(sealed)
	if got := len(apnsAlertPayload(encoded)); got > 4096 {
		t.Fatalf("APNs payload at MaxPushPlaintextBytes = %d bytes, want <= 4096", got)
	}
	if got := len("attn") + len(encoded); got > 4096 {
		t.Fatalf("FCM data payload at MaxPushPlaintextBytes = %d bytes, want <= 4096", got)
	}

	over, err := key.Seal(make([]byte, MaxPushPlaintextBytes+1))
	if err != nil {
		t.Fatalf("sealing over budget: %v", err)
	}
	if got := len(apnsAlertPayload(base64.RawURLEncoding.EncodeToString(over))); got <= 4096 {
		t.Fatalf("APNs payload at MaxPushPlaintextBytes+1 = %d bytes, want > 4096 so MaxPushPlaintextBytes stays tight", got)
	}
}
