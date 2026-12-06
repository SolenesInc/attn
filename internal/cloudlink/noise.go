package cloudlink

import (
	"crypto/hkdf"
	"crypto/mlkem"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"slices"

	"github.com/flynn/noise"
)

var cipherSuite = noise.NewCipherSuite(noise.DH25519, noise.CipherChaChaPoly, noise.HashSHA256)

const pskPlacement = 2

const noiseTagSize = 16

// MaxMessageBytes is the largest Home Gateway message that fits one Cloud Relay frame once sealed.
const MaxMessageBytes = maxCloudRelayFrame - envelopeHeader - noiseTagSize

const hybridPSKInfo = "attn-cloud/v1 noise psk"

type handshakeKind byte

const (
	handshakeClassicalPaired handshakeKind = 1
	handshakeClassicalPair   handshakeKind = 2
	handshakePaired          handshakeKind = 3
	handshakePair            handshakeKind = 4
)

type firstMessage struct {
	ProfileID string `json:"profile_id,omitempty"`
	PairingID string `json:"pairing_id,omitempty"`
	PhoneName string `json:"device_name,omitempty"`
	MLKEMKey  string `json:"mlkem_ek,omitempty"`
}

func prologue(phoneSignPub []byte) []byte {
	return append([]byte("attn-cloud/v1 noise\n"), phoneSignPub...)
}

func hybridPSK(sharedKey, qrSecret []byte) []byte {
	psk, _ := hkdf.Key(sha256.New, slices.Concat(sharedKey, qrSecret), nil, hybridPSKInfo, 32)
	return psk
}

type transport struct {
	send *noise.CipherState
	recv *noise.CipherState
}

func (t transport) seal(plaintext []byte) ([]byte, error) {
	if len(plaintext) > MaxMessageBytes {
		return nil, fmt.Errorf("a Home Gateway message of %d bytes does not fit the Cloud Relay's %d-byte frame; at most %d bytes fit after the envelope and the Noise tag", len(plaintext), maxCloudRelayFrame, MaxMessageBytes)
	}
	return t.send.Encrypt(nil, nil, plaintext)
}

func (t transport) open(ciphertext []byte) ([]byte, error) {
	return t.recv.Decrypt(nil, nil, ciphertext)
}

type answered struct {
	reply      []byte
	peerStatic []byte
	claim      firstMessage
	pairing    bool
	transport  transport
}

type encapsulator func(*mlkem.EncapsulationKey768) (sharedKey, ciphertext []byte)

var encapsulate encapsulator = (*mlkem.EncapsulationKey768).Encapsulate

type admitter func(claim firstMessage, phoneNoisePub []byte) (qrSecret []byte, err error)

func (k handshakeKind) pairing() bool { return k == handshakePair || k == handshakeClassicalPair }

func readClaim(kind handshakeKind, static noise.DHKey, phoneSignPub, msg1 []byte, rng io.Reader) (*noise.HandshakeState, firstMessage, error) {
	cfg := noise.Config{
		CipherSuite: cipherSuite, Random: rng, Pattern: noise.HandshakeIK,
		Prologue: prologue(phoneSignPub), StaticKeypair: static,
	}
	if kind != handshakeClassicalPaired {
		cfg.PresharedKeyPlacement = pskPlacement
	}
	hs, err := noise.NewHandshakeState(cfg)
	if err != nil {
		return nil, firstMessage{}, err
	}
	payload, _, _, err := hs.ReadMessage(nil, msg1)
	if err != nil {
		return nil, firstMessage{}, fmt.Errorf("reading a phone's handshake of kind %d: %w", kind, err)
	}
	claim, err := parseClaim(kind.pairing(), payload)
	if err != nil {
		return nil, firstMessage{}, err
	}
	return hs, claim, nil
}

func answer(kind handshakeKind, static noise.DHKey, phoneSignPub, msg1 []byte, rng io.Reader, encapsulate encapsulator, admit admitter) (answered, error) {
	hs, claim, err := readClaim(kind, static, phoneSignPub, msg1, rng)
	if err != nil {
		return answered{}, err
	}
	qrSecret, err := admit(claim, hs.PeerStatic())
	if err != nil {
		return answered{}, err
	}
	ek, err := mlkemKey(claim)
	if err != nil {
		return answered{}, err
	}
	sharedKey, ciphertext := encapsulate(ek)
	if err := hs.SetPresharedKey(hybridPSK(sharedKey, qrSecret)); err != nil {
		return answered{}, err
	}
	msg2, initiatorToResponder, responderToInitiator, err := hs.WriteMessage(nil, nil)
	if err != nil {
		return answered{}, err
	}
	return answered{
		reply: slices.Concat(ciphertext, msg2), peerStatic: hs.PeerStatic(), claim: claim, pairing: kind.pairing(),
		transport: transport{send: responderToInitiator, recv: initiatorToResponder},
	}, nil
}

func parseClaim(pairing bool, payload []byte) (firstMessage, error) {
	var claim firstMessage
	if err := json.Unmarshal(payload, &claim); err != nil {
		return firstMessage{}, fmt.Errorf("a phone's handshake payload is not a JSON object: %w", err)
	}
	if pairing && claim.PairingID == "" {
		return firstMessage{}, errors.New("a pairing handshake named no pairing_id; scan the QR code again")
	}
	if !pairing && claim.ProfileID == "" {
		return firstMessage{}, errors.New("a paired phone's handshake named no profile_id")
	}
	return claim, nil
}

func mlkemKey(claim firstMessage) (*mlkem.EncapsulationKey768, error) {
	raw, err := base64.RawURLEncoding.DecodeString(claim.MLKEMKey)
	if err != nil {
		return nil, fmt.Errorf("a handshake's mlkem_ek is not base64url: %w", err)
	}
	ek, err := mlkem.NewEncapsulationKey768(raw)
	if err != nil {
		return nil, fmt.Errorf("a handshake's mlkem_ek of %d bytes is not an ML-KEM-768 encapsulation key: %w", len(raw), err)
	}
	return ek, nil
}
