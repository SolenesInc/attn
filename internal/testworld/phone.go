package testworld

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/hkdf"
	"crypto/mlkem"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"slices"
	"sync/atomic"
	"testing"

	"github.com/flynn/noise"
	"golang.org/x/crypto/chacha20poly1305"
	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

type Phone struct {
	t     *testing.T
	cloud *Cloud
	name  string
	sign  ed25519.PrivateKey
	noise noise.DHKey
	// pushKeys holds the push keys the home's welcomes carried, by base64url key id, as the phone app's keychain does.
	pushKeys map[string][]byte
}

type PhoneQR struct {
	Cloud        string `json:"cloud"`
	HomeID       string `json:"home_id"`
	HomeNoisePub string `json:"home_noise_pub"`
	ProfileID    string `json:"profile_id"`
	PairingID    string `json:"pairing_id"`
	Secret       string `json:"secret"`
}

func ParsePhoneQR(t *testing.T, qr string) PhoneQR {
	t.Helper()
	var parsed PhoneQR
	if err := json.Unmarshal([]byte(qr), &parsed); err != nil {
		t.Fatalf("QR payload %q: %v", qr, err)
	}
	return parsed
}

func NewPhone(t *testing.T, cloud *Cloud, name string) *Phone {
	_, sign, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	key, err := noise.DH25519.GenerateKeypair(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	return &Phone{t: t, cloud: cloud, name: name, sign: sign, noise: key, pushKeys: map[string][]byte{}}
}

func (p *Phone) PhoneID() string { return keyID(p.sign.Public().(ed25519.PublicKey)) }

// ErrNotAdmitted is the Cloud Relay closing a phone socket with 4403. The error's text carries the Cloud Relay's reason.
var ErrNotAdmitted = errors.New("the Cloud Relay closed the phone socket with 4403")

type PhoneSocket struct {
	t      *testing.T
	phone  *Phone
	homeID string
	conn   *websocket.Conn
	connID uint32
	send   *noise.CipherState
	recv   *noise.CipherState
	api    atomic.Int64
	parts  []byte
}

func (p *Phone) Dial(qr PhoneQR) (*PhoneSocket, error) {
	return p.dial(qr, nil)
}

func (p *Phone) DialToPair(qr PhoneQR) (*PhoneSocket, error) {
	token, err := hkdf.Key(sha256.New, mustUnb64(qr.Secret), nil, "attn-cloud/v1 relay token", sha256.Size)
	if err != nil {
		p.t.Fatal(err)
	}
	return p.dial(qr, token)
}

func (p *Phone) dial(qr PhoneQR, relayToken []byte) (*PhoneSocket, error) {
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	pub := b64(p.sign.Public().(ed25519.PublicKey))
	conn, _, err := websocket.Dial(ctx, websocketURL(p.cloud.URL)+"/v1/homes/"+qr.HomeID+"/device?device_sign_pub="+pub, nil)
	if err != nil {
		return nil, err
	}
	conn.SetReadLimit(-1)
	s := &PhoneSocket{t: p.t, phone: p, homeID: qr.HomeID, conn: conn}
	p.t.Cleanup(func() { conn.CloseNow() })
	challenge, err := s.read()
	if err = notAdmitted(err); err != nil {
		return nil, err
	}
	if challenge.kind != frameChallenge {
		p.t.Fatalf("phone socket: frame %d before the challenge", challenge.kind)
	}
	message := append([]byte("attn-cloud/v1 auth device\n"+qr.HomeID+"\n"), challenge.payload...)
	s.write(encodeEnvelope(frameAuth, 0, append(ed25519.Sign(p.sign, message), relayToken...)))
	for {
		f, err := s.read()
		if err = notAdmitted(err); err != nil {
			return nil, err
		}
		if f.kind == frameReady {
			s.connID = f.connID
			return s, nil
		}
		if f.kind != framePresence {
			p.t.Fatalf("phone socket: frame %d while waiting for ready: %s", f.kind, f.payload)
		}
	}
}

func notAdmitted(err error) error {
	var closed websocket.CloseError
	if errors.As(err, &closed) && closed.Code == 4403 {
		return fmt.Errorf("%w: %s", ErrNotAdmitted, closed.Reason)
	}
	return err
}

func websocketURL(httpURL string) string { return "ws" + httpURL[len("http"):] }

func (s *PhoneSocket) write(data []byte) {
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if err := s.conn.Write(ctx, websocket.MessageBinary, data); err != nil {
		s.t.Fatalf("phone socket write: %v", err)
	}
}

func (s *PhoneSocket) read() (envelope, error) {
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	return s.readUntil(ctx)
}

func (s *PhoneSocket) readUntil(ctx context.Context) (envelope, error) {
	for {
		kind, data, err := s.conn.Read(ctx)
		if err != nil {
			return envelope{}, err
		}
		if kind == websocket.MessageBinary {
			return decodeEnvelope(data)
		}
	}
}

func (s *PhoneSocket) AwaitPresence(online bool) {
	s.t.Helper()
	want := byte(0)
	if online {
		want = 1
	}
	for {
		f, err := s.read()
		if err != nil {
			s.t.Fatalf("phone socket: waiting for presence %d: %v", want, err)
		}
		if f.kind == framePresence && len(f.payload) == 1 && f.payload[0] == want {
			return
		}
	}
}

func (s *PhoneSocket) AwaitClosed() websocket.StatusCode {
	s.t.Helper()
	for {
		_, err := s.read()
		if err == nil {
			continue
		}
		if code := websocket.CloseStatus(err); code != -1 {
			return code
		}
		s.t.Fatalf("phone socket ended without a close frame: %v", err)
	}
}

// ErrHandshakeRefused is a home's empty answer to a handshake, which it sends before it closes the phone.
var ErrHandshakeRefused = errors.New("the home refused the handshake")

const (
	handshakeClassicalPaired byte = 1
	handshakeClassicalPair   byte = 2
	handshakePaired          byte = 3
	handshakePair            byte = 4
)

func (s *PhoneSocket) Pair(qr PhoneQR) error {
	return s.handshake(handshakePair, qr, map[string]string{"pairing_id": qr.PairingID, "device_name": s.phone.name}, mustUnb64(qr.Secret))
}

func (s *PhoneSocket) Resume(qr PhoneQR) error {
	return s.handshake(handshakePaired, qr, map[string]string{"profile_id": qr.ProfileID}, nil)
}

// OfferClassicalPair and OfferClassicalResume send the first handshake message of a phone app from before the hybrid handshake, and leave the socket to await a reply.
func (s *PhoneSocket) OfferClassicalPair(qr PhoneQR) {
	cfg := s.noiseConfig(qr)
	cfg.PresharedKeyPlacement, cfg.PresharedKey = 2, mustUnb64(qr.Secret)
	s.sendFirstMessage(handshakeClassicalPair, cfg, map[string]string{"pairing_id": qr.PairingID, "device_name": s.phone.name})
}

func (s *PhoneSocket) OfferClassicalResume(qr PhoneQR) {
	s.sendFirstMessage(handshakeClassicalPaired, s.noiseConfig(qr), map[string]string{"profile_id": qr.ProfileID})
}

func (s *PhoneSocket) noiseConfig(qr PhoneQR) noise.Config {
	return noise.Config{
		CipherSuite: noise.NewCipherSuite(noise.DH25519, noise.CipherChaChaPoly, noise.HashSHA256),
		Pattern:     noise.HandshakeIK, Initiator: true, StaticKeypair: s.phone.noise, PeerStatic: mustUnb64(qr.HomeNoisePub),
		Prologue: append([]byte("attn-cloud/v1 noise\n"), s.phone.sign.Public().(ed25519.PublicKey)...),
	}
}

func (s *PhoneSocket) sendFirstMessage(kind byte, cfg noise.Config, first map[string]string) *noise.HandshakeState {
	hs, err := noise.NewHandshakeState(cfg)
	if err != nil {
		s.t.Fatal(err)
	}
	payload, _ := json.Marshal(first)
	msg1, _, _, err := hs.WriteMessage(nil, payload)
	if err != nil {
		s.t.Fatal(err)
	}
	s.write(encodeEnvelope(frameData, s.connID, append([]byte{kind}, msg1...)))
	return hs
}

func (s *PhoneSocket) handshake(kind byte, qr PhoneQR, first map[string]string, qrSecret []byte) error {
	s.t.Helper()
	cfg := s.noiseConfig(qr)
	cfg.PresharedKeyPlacement = 2
	mlkemKey, err := mlkem.GenerateKey768()
	if err != nil {
		s.t.Fatal(err)
	}
	first["mlkem_ek"] = b64(mlkemKey.EncapsulationKey().Bytes())
	hs := s.sendFirstMessage(kind, cfg, first)
	reply, err := s.handshakeReply()
	if err != nil {
		return err
	}
	if len(reply) == 0 {
		for {
			if _, err := s.read(); err != nil {
				return fmt.Errorf("%w; then %w", ErrHandshakeRefused, err)
			}
		}
	}
	if len(reply) < mlkem.CiphertextSize768 {
		s.t.Fatalf("the home's handshake reply is %d bytes, shorter than an ML-KEM-768 ciphertext", len(reply))
	}
	sharedKey, err := mlkemKey.Decapsulate(reply[:mlkem.CiphertextSize768])
	if err != nil {
		s.t.Fatal(err)
	}
	psk, _ := hkdf.Key(sha256.New, slices.Concat(sharedKey, qrSecret), nil, "attn-cloud/v1 noise psk", 32)
	if err := hs.SetPresharedKey(psk); err != nil {
		s.t.Fatal(err)
	}
	if _, s.send, s.recv, err = hs.ReadMessage(nil, reply[mlkem.CiphertextSize768:]); err != nil {
		s.t.Fatalf("reading the home's handshake reply: %v", err)
	}
	return nil
}

func (s *PhoneSocket) handshakeReply() ([]byte, error) {
	for {
		reply, err := s.read()
		if err != nil {
			return nil, err
		}
		if reply.kind == framePresence {
			continue
		}
		if reply.kind != frameData {
			s.t.Fatalf("phone socket: frame %d while waiting for the handshake reply", reply.kind)
		}
		return reply.payload, nil
	}
}

// sendsPartsAPI is the first phone api whose app sends a message larger than one frame as part frames.
const sendsPartsAPI = 34

func (s *PhoneSocket) Send(message any) {
	s.t.Helper()
	if hello, ok := message.(homegateway.HomeGatewayHello); ok {
		s.api.Store(int64(hello.API))
	}
	if s.api.Load() < sendsPartsAPI {
		s.sendFrame(PhoneFrame(s.t, message))
		return
	}
	for _, frame := range phoneFrames(phoneMessage(s.t, message)) {
		s.sendFrame(frame)
	}
}

// SendAllButTheLastPart sends a message larger than one frame up to its last part, which finish sends.
func (s *PhoneSocket) SendAllButTheLastPart(message any) (finish func()) {
	s.t.Helper()
	frames := phoneFrames(phoneMessage(s.t, message))
	if len(frames) < 2 {
		s.t.Fatalf("%T fits one frame, so it has no part to hold back", message)
	}
	last := len(frames) - 1
	for _, frame := range frames[:last] {
		s.sendFrame(frame)
	}
	return func() { s.sendFrame(frames[last]) }
}

func (s *PhoneSocket) sendFrame(plaintext []byte) {
	s.t.Helper()
	sealed, err := s.send.Encrypt(nil, nil, plaintext)
	if err != nil {
		s.t.Fatal(err)
	}
	s.write(encodeEnvelope(frameData, s.connID, sealed))
}

func phoneFrames(message []byte) [][]byte {
	if len(message) <= cloudlink.MaxMessageBytes {
		return [][]byte{message}
	}
	var frames [][]byte
	for slice := range slices.Chunk(message, cloudlink.MaxMessageBytes-2) {
		frames = append(frames, append([]byte{protocol.BinaryFrameTypePart, 0}, slice...))
	}
	frames[len(frames)-1][1] = 1
	return frames
}

// PhoneFrame is message as the phone app frames a Home Gateway command: JSON without HTML escaping, no larger than the
// frame the Cloud Relay carries to the home.
func PhoneFrame(t testing.TB, message any) []byte {
	t.Helper()
	plaintext := phoneMessage(t, message)
	if len(plaintext) > cloudlink.MaxMessageBytes {
		t.Fatalf("a phone app never sends a %d-byte command in one frame, which carries at most cloudlink.MaxMessageBytes=%d", len(plaintext), cloudlink.MaxMessageBytes)
	}
	return plaintext
}

func phoneMessage(t testing.TB, message any) []byte {
	t.Helper()
	var frame bytes.Buffer
	encoder := json.NewEncoder(&frame)
	encoder.SetEscapeHTML(false)
	if err := encoder.Encode(message); err != nil {
		t.Fatal(err)
	}
	return bytes.TrimSuffix(frame.Bytes(), []byte("\n"))
}

// PhoneDelivery is a message from the home, or HomeOnline: the Cloud Relay saying whether the home is online.
type PhoneDelivery struct {
	Message    json.RawMessage
	HomeOnline *bool
}

// Receive waits with no guard for what reaches the phone next, for a reader that runs until the socket closes.
func (s *PhoneSocket) Receive() (PhoneDelivery, error) {
	for {
		f, err := s.readUntil(context.Background())
		if err != nil {
			return PhoneDelivery{}, err
		}
		switch f.kind {
		case framePresence:
			s.parts = nil
			online := len(f.payload) == 1 && f.payload[0] == 1
			return PhoneDelivery{HomeOnline: &online}, nil
		case frameData:
			message, whole, err := s.join(f.payload)
			if err != nil {
				return PhoneDelivery{}, err
			}
			if whole {
				return PhoneDelivery{Message: message}, nil
			}
		default:
			return PhoneDelivery{}, fmt.Errorf("phone socket: unexpected frame %d", f.kind)
		}
	}
}

// join decrypts a data frame and joins part frames into the message they carry, as a phone app of
// protocol.HomeGatewayPartsAPI does; whole is false while a message is held in part.
func (s *PhoneSocket) join(payload []byte) (message []byte, whole bool, err error) {
	plaintext, err := s.recv.Decrypt(nil, nil, payload)
	if err != nil {
		return nil, false, fmt.Errorf("decrypting the home's message: %w", err)
	}
	if len(plaintext) == 0 || plaintext[0] != protocol.BinaryFrameTypePart {
		return plaintext, true, nil
	}
	if api := s.api.Load(); api < protocol.HomeGatewayPartsAPI {
		return nil, false, fmt.Errorf("the home sent a part frame to a phone of api %d, which reads none", api)
	}
	if len(plaintext) < 2 || plaintext[1] > 1 {
		return nil, false, fmt.Errorf("a part frame of %d bytes is malformed: % x", len(plaintext), plaintext[:min(len(plaintext), 2)])
	}
	s.parts = append(s.parts, plaintext[2:]...)
	if plaintext[1] == 0 {
		return nil, false, nil
	}
	message, s.parts = s.parts, nil
	return message, true, nil
}

// Close leaves the Cloud Relay as a phone app does when it goes away.
func (s *PhoneSocket) Close() {
	s.conn.CloseNow()
}

func (s *PhoneSocket) Next() (json.RawMessage, error) {
	for {
		f, err := s.read()
		if err != nil {
			return nil, err
		}
		switch f.kind {
		case framePresence:
			s.parts = nil
			continue
		case frameData:
			message, whole, err := s.join(f.payload)
			if err != nil {
				return nil, err
			}
			if whole {
				return message, nil
			}
		default:
			return nil, fmt.Errorf("phone socket: unexpected frame %d", f.kind)
		}
	}
}

func (s *PhoneSocket) Hello() homegateway.HomeGatewayWelcome {
	s.t.Helper()
	return s.HelloAt(homegateway.APIVersion)
}

// HelloAt opens as a phone app that speaks api.
func (s *PhoneSocket) HelloAt(api int) homegateway.HomeGatewayWelcome {
	s.t.Helper()
	s.Send(homegateway.HomeGatewayHello{Cmd: "hello", API: api, DeviceID: s.phone.PhoneID()})
	raw, err := s.Next()
	if err != nil {
		s.t.Fatalf("waiting for welcome: %v", err)
	}
	var welcome homegateway.HomeGatewayWelcome
	if err := json.Unmarshal(raw, &welcome); err != nil || welcome.Event != "welcome" {
		s.t.Fatalf("home answered hello with %s", raw)
	}
	if welcome.PushKey != nil {
		s.phone.pushKeys[welcome.PushKey.ID] = mustUnb64(welcome.PushKey.Key)
	}
	return welcome
}

// PushAskChoice is one choice carried inside a push note's ask metadata.
type PushAskChoice struct {
	Label       string `json:"label"`
	Description string `json:"description,omitempty"`
}

// PushAskMeta is the single-question metadata carried inside an ask push note.
type PushAskMeta struct {
	QuestionKey   string          `json:"question_key,omitempty"`
	QuestionKind  string          `json:"question_kind,omitempty"`
	Prompt        string          `json:"prompt,omitempty"`
	Choices       []PushAskChoice `json:"choices,omitempty"`
	Recommended   string          `json:"recommended,omitempty"`
	QuestionCount int             `json:"question_count"`
	InlineReply   bool            `json:"inline_reply,omitempty"`
}

// PushApproval names the call a chat's needs_approval push answers, and the patterns its Always action sends; Partial says the text shows only part of the command, so the push offers Refuse alone.
type PushApproval struct {
	Call     string   `json:"call"`
	Patterns []string `json:"patterns,omitempty"`
	Partial  bool     `json:"partial,omitempty"`
}

// PushNote is what a phone's Notification Service Extension reads after it opens a push.
type PushNote struct {
	V           int           `json:"v"`
	Type        string        `json:"type"`
	ID          string        `json:"id"`
	Time        int64         `json:"time"`
	HomeID      string        `json:"home_id"`
	HomeName    string        `json:"home_name"`
	ProfileID   string        `json:"profile_id"`
	ProfileName string        `json:"profile_name"`
	SessionID   string        `json:"session_id"`
	Title       string        `json:"title"`
	Kind        string        `json:"kind"`
	Text        string        `json:"text"`
	AskID       string        `json:"ask_id"`
	Ask         *PushAskMeta  `json:"ask,omitempty"`
	Approval    *PushApproval `json:"approval,omitempty"`
	ChatReply   bool          `json:"chat_reply"`
	InlineReply bool          `json:"inline_reply"`
	Truncated   bool          `json:"truncated"`
}

// PushClear is what a phone opens from a silent clear push.
type PushClear struct {
	V         int      `json:"v"`
	Type      string   `json:"type"`
	HomeID    string   `json:"home_id"`
	ProfileID string   `json:"profile_id"`
	IDs       []string `json:"ids"`
	Time      int64    `json:"time"`
}

func (p *Phone) SignPub() string { return b64(p.sign.Public().(ed25519.PublicKey)) }

// RegisterForPush registers an APNs token as the phone does once the home has allowed it. Pushes are visible only
// through the stand-in Cloud Relay, so a test that reads them skips under ATTN_TEST_CLOUD_URL.
func (s *PhoneSocket) RegisterForPush() {
	s.t.Helper()
	cloud := s.phone.cloud
	if cloud.cloudRelay == nil {
		s.t.Skip("pushes are visible only through the fake Cloud Relay; this run uses ATTN_TEST_CLOUD_URL")
	}
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	pub := s.phone.SignPub()
	if err := cloud.cloudRelay.awaitAllowed(ctx, s.homeID, pub); err != nil {
		s.t.Fatal(err)
	}
	const environment, token = "sandbox", "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
	sig := ed25519.Sign(s.phone.sign, []byte("attn-cloud/v1 push-token\n"+s.homeID+"\n"+pub+"\n"+environment+"\n"+token))
	body, _ := json.Marshal(map[string]string{"device_sign_pub": pub, "platform": "apns", "environment": environment, "token": token, "sig": b64(sig)})
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, cloud.URL+"/v1/homes/"+s.homeID+"/push-token", bytes.NewReader(body))
	if err != nil {
		s.t.Fatal(err)
	}
	res, err := http.DefaultClient.Do(req)
	if err != nil {
		s.t.Fatal(err)
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		s.t.Fatalf("registering a push token: the Cloud Relay answered %d", res.StatusCode)
	}
}

// OpenPush decrypts a push addressed to this phone the way the phone app's extension does: with the push key a
// welcome carried that its id names.
func (p *Phone) OpenPush(push Push) (PushNote, error) {
	sealed, err := base64.RawURLEncoding.DecodeString(push.Ciphertext)
	if err != nil {
		return PushNote{}, err
	}
	plaintext, err := p.openWithPushKey(sealed)
	if err != nil {
		return PushNote{}, fmt.Errorf("opening the push: %w", err)
	}
	var note PushNote
	return note, json.Unmarshal(plaintext, &note)
}

// OpenPushClear decrypts a silent clear push addressed to this phone.
func (p *Phone) OpenPushClear(push Push) (PushClear, error) {
	sealed, err := base64.RawURLEncoding.DecodeString(push.Ciphertext)
	if err != nil {
		return PushClear{}, err
	}
	plaintext, err := p.openWithPushKey(sealed)
	if err != nil {
		return PushClear{}, fmt.Errorf("opening the push clear: %w", err)
	}
	var clear PushClear
	return clear, json.Unmarshal(plaintext, &clear)
}

const pushKeyIDBytes = 8

func (p *Phone) openWithPushKey(sealed []byte) ([]byte, error) {
	if len(sealed) < pushKeyIDBytes+chacha20poly1305.NonceSize {
		return nil, fmt.Errorf("%d bytes is too short for a note sealed with a push key", len(sealed))
	}
	key, ok := p.pushKeys[b64(sealed[:pushKeyIDBytes])]
	if !ok {
		return nil, fmt.Errorf("no push key has id %s", b64(sealed[:pushKeyIDBytes]))
	}
	aead, err := chacha20poly1305.New(key)
	if err != nil {
		return nil, err
	}
	nonce := sealed[pushKeyIDBytes : pushKeyIDBytes+chacha20poly1305.NonceSize]
	return aead.Open(nil, nonce, sealed[pushKeyIDBytes+chacha20poly1305.NonceSize:], nil)
}
