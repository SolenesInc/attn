package cloudlink

import (
	"encoding/json"
	"errors"
	"fmt"

	"golang.org/x/crypto/chacha20poly1305"
)

// MaxPushPlaintextBytes is the largest JSON plaintext that fits both APNs and FCM after sealing: APNs 4,096 B cap
// - 111 B alert JSON wrapper = 3,985 base64url chars = 2,988 B sealed (stricter than FCM's 3,069 B, so fitting
// APNs fits both) - 36 B push key overhead (8 B key id + 12 B nonce + 16 B tag) = 2,952 B.
const MaxPushPlaintextBytes = 2952

const pushKeyIDBytes = 8

type PushKey struct {
	ID  []byte
	Key []byte
}

func NewPushKey() PushKey {
	return PushKey{ID: randomBytes(pushKeyIDBytes), Key: randomBytes(chacha20poly1305.KeySize)}
}

var (
	ErrLinkDown              = errors.New("the home is not connected to Attn Cloud")
	ErrSilentPushUnsupported = errors.New("the Cloud Relay does not advertise push_silent")
)

type pushFrame struct {
	Phone      string `json:"device"`
	Ciphertext string `json:"ciphertext"`
	CollapseID string `json:"collapse_id"`
	Silent     bool   `json:"silent,omitempty"`
}

func (k PushKey) Seal(plaintext []byte) ([]byte, error) {
	aead, err := chacha20poly1305.New(k.Key)
	if err != nil {
		return nil, err
	}
	nonce := randomBytes(aead.NonceSize())
	sealed := append(append([]byte{}, k.ID...), nonce...)
	return aead.Seal(sealed, nonce, plaintext, nil), nil
}

func (l *Link) PushCapabilities() (connected, pushSilent bool) {
	l.mu.Lock()
	s := l.session
	l.mu.Unlock()
	if s == nil {
		return false, false
	}
	return true, s.pushSilent
}

func (l *Link) Push(p Pairing, plaintext []byte, collapseID string) error {
	return l.push(p, plaintext, collapseID, false)
}

func (l *Link) PushSilent(p Pairing, plaintext []byte, collapseID string) error {
	return l.push(p, plaintext, collapseID, true)
}

func (l *Link) push(p Pairing, plaintext []byte, collapseID string, silent bool) error {
	if p.PushKey == nil {
		return fmt.Errorf("phone %s has no push key yet; it gets one when it next connects", p.PhoneID)
	}
	l.mu.Lock()
	s := l.session
	l.mu.Unlock()
	if s == nil {
		return ErrLinkDown
	}
	if silent && !s.pushSilent {
		return ErrSilentPushUnsupported
	}
	sealed, err := p.PushKey.Seal(plaintext)
	if err != nil {
		return err
	}
	payload, err := json.Marshal(pushFrame{Phone: b64(p.PhoneSignPub), Ciphertext: b64(sealed), CollapseID: collapseID, Silent: silent})
	if err != nil {
		return err
	}
	if err := s.write(framePush, 0, payload); err != nil {
		return fmt.Errorf("%w: %w", ErrLinkDown, err)
	}
	return nil
}

func (l *Link) HomeName() string { return l.cfg.HomeName }
