package cloudlink

import (
	"crypto/ecdh"
	"crypto/hpke"
	"encoding/json"
	"errors"
	"fmt"

	"golang.org/x/crypto/chacha20poly1305"
)

// PushInfo binds a push's HPKE context; the phone's Notification Service Extension opens it with the same string.
const PushInfo = "attn push v1"

// MaxPushPlaintextBytes is the largest JSON plaintext that fits both APNs and FCM under either sealing:
// APNs 4,096 B cap - 111 B alert JSON wrapper = 3,985 base64url chars = 2,988 B sealed (stricter than FCM's
// 3,069 B, so fitting APNs fits both). A push key's 36 B overhead (8 B key id + 12 B nonce + 16 B tag) leaves
// 2,952 B; HPKE's 48 B (32 B encapped X25519 key + 16 B tag) leaves 2,940 B, the cap while phones without a
// push key still get HPKE.
const MaxPushPlaintextBytes = 2940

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

// SealPush encrypts plaintext to a phone's Noise static key with HPKE: DHKEM(X25519, HKDF-SHA256), HKDF-SHA256,
// ChaCha20-Poly1305. The result is the 32-byte encapsulated key followed by the ciphertext.
func SealPush(phoneNoisePub, plaintext []byte) ([]byte, error) {
	pub, err := ecdh.X25519().NewPublicKey(phoneNoisePub)
	if err != nil {
		return nil, fmt.Errorf("the phone's Noise key: %w", err)
	}
	recipient, err := hpke.NewDHKEMPublicKey(pub)
	if err != nil {
		return nil, err
	}
	return hpke.Seal(recipient, hpke.HKDFSHA256(), hpke.ChaCha20Poly1305(), []byte(PushInfo), plaintext)
}

func sealFor(p Pairing, plaintext []byte) ([]byte, error) {
	if p.PushKey != nil {
		return p.PushKey.Seal(plaintext)
	}
	return SealPush(p.PhoneNoisePub, plaintext)
}

// Push asks Attn Cloud to deliver plaintext, sealed for the paired phone, as a notification. A pairing with a push
// key gets it sealed under that key; one without, which has only ever connected classically, gets HPKE. It returns ErrLinkDown
// when the frame did not reach the socket; the caller decides whether to wait for NextConnect. The Cloud Relay reports its
// own refusals as error frames.
func (l *Link) Push(p Pairing, plaintext []byte, collapseID string) error {
	sealed, err := sealFor(p, plaintext)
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
