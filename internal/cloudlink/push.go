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

// PushKey seals a pairing's push notes. The home sends it to the phone only over a hybrid session, so it is as
// secret as that session.
type PushKey struct {
	ID  []byte
	Key []byte
}

func NewPushKey() PushKey {
	return PushKey{ID: randomBytes(pushKeyIDBytes), Key: randomBytes(chacha20poly1305.KeySize)}
}

var ErrLinkDown = errors.New("the home is not connected to Attn Cloud")

type pushFrame struct {
	Phone      string `json:"device"`
	Ciphertext string `json:"ciphertext"`
	CollapseID string `json:"collapse_id"`
}

// Seal encrypts plaintext with ChaCha20-Poly1305 under the push key. The result is the key id, the 12-byte
// random nonce, then the ciphertext and its tag.
func (k PushKey) Seal(plaintext []byte) ([]byte, error) {
	aead, err := chacha20poly1305.New(k.Key)
	if err != nil {
		return nil, err
	}
	nonce := randomBytes(aead.NonceSize())
	sealed := append(append([]byte{}, k.ID...), nonce...)
	return aead.Seal(sealed, nonce, plaintext, nil), nil
}

// Push asks Attn Cloud to deliver plaintext, sealed under the pairing's push key, as a notification. A pairing with
// no push key, which has not connected since its phone could take one, gets nothing. It returns ErrLinkDown
// when the frame did not reach the socket; the caller decides whether to wait for NextConnect. The Cloud Relay reports its
// own refusals as error frames.
func (l *Link) Push(p Pairing, plaintext []byte, collapseID string) error {
	if p.PushKey == nil {
		return fmt.Errorf("phone %s has no push key yet; it gets one when it next connects", p.PhoneID)
	}
	sealed, err := p.PushKey.Seal(plaintext)
	if err != nil {
		return err
	}
	payload, err := json.Marshal(pushFrame{Phone: b64(p.PhoneSignPub), Ciphertext: b64(sealed), CollapseID: collapseID})
	if err != nil {
		return err
	}
	l.mu.Lock()
	s := l.session
	l.mu.Unlock()
	if s == nil {
		return ErrLinkDown
	}
	if err := s.write(framePush, 0, payload); err != nil {
		return fmt.Errorf("%w: %w", ErrLinkDown, err)
	}
	return nil
}

func (l *Link) HomeName() string { return l.cfg.HomeName }
