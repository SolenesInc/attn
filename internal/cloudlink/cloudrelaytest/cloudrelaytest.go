// Package cloudrelaytest checks a Cloud Relay against docs/internal/cloud-relay-contract.md through its public HTTP and WebSocket
// boundary. It keeps its own copy of the contract's numbers and strings, so a change to attn's clients or stand-in
// Cloud Relay fails here instead of moving the contract with it.
package cloudrelaytest

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base32"
	"encoding/base64"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"regexp"
	"strings"
	"testing"
	"time"

	"nhooyr.io/websocket"
)

const (
	challenge = 1
	auth      = 2
	ready     = 3
	open      = 4
	data      = 5
	closeConn = 6
	allowlist = 7
	presence  = 8
	failure   = 9
	push      = 10

	closedByHome   = 4000
	badFrame       = 4400
	authFailed     = 4401
	notAdmitted    = 4403
	replacedByNew  = 4409
	notAdmittedWhy = "device is not on the home's allowlist and no pairing window is open"
	noTokenWhy     = "pairing needs a relay token; update the attn app"
	wrongTokenWhy  = "relay token matches no open pairing"
	allowlistLimit = 1000
	pairingsLimit  = 100
	newHomesLimit  = 100
	pushToken      = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
	fcmToken       = "dQw4w9WgXcQ:APA91bHun4MxP5egoKMwt2KZFBaFUH-1RYqx6xwPqXm2BpGb1Ojt4yH0nSQ_xgl3vA9eLmnT6rKcVdJwYhZp8uFs2NkRb7QeWiTo5aCyDgXz3MlUjHnS"
)

// replyWait is a tripwire for a Cloud Relay that never answers. A local Cloud Relay answers in milliseconds.
const replyWait = 30 * time.Second

// Run drives the Cloud Relay at baseURL through the contract. Run it against a fresh Cloud Relay of your own, because it uses up the day's new homes.
func Run(t *testing.T, baseURL string) {
	r := cloudRelay{base: strings.TrimRight(baseURL, "/")}
	t.Run("version", r.version)
	t.Run("routes", r.routes)
	t.Run("registration", r.registration)
	t.Run("home authentication", r.homeAuthentication)
	t.Run("device admission", r.deviceAdmission)
	t.Run("device authentication", r.deviceAuthentication)
	t.Run("relay token", r.relayToken)
	t.Run("data", r.routing)
	t.Run("close", r.closing)
	t.Run("presence", r.presenceChanges)
	t.Run("a newer home replaces the older", r.replacement)
	t.Run("frames", r.frames)
	t.Run("heartbeat", r.heartbeat)
	t.Run("allowlist", r.allowlists)
	t.Run("push tokens", r.pushTokens)
	t.Run("push frames", r.pushFrames)
	t.Run("new homes past the limit", r.newHomeLimit)
}

type cloudRelay struct{ base string }

type key struct {
	private ed25519.PrivateKey
	pub     string
}

func newKey(t *testing.T) key {
	t.Helper()
	pub, private, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	return key{private, b64(pub)}
}

func (k key) sign(message []byte) string { return b64(ed25519.Sign(k.private, message)) }

func b64(raw []byte) string { return base64.RawURLEncoding.EncodeToString(raw) }

func envelope(kind byte, connID uint32, payload []byte) []byte {
	out := append([]byte{1, kind, 0, 0, 0, 0}, payload...)
	binary.BigEndian.PutUint32(out[2:6], connID)
	return out
}

type frame struct {
	kind    byte
	connID  uint32
	payload []byte
}

type socket struct {
	t    *testing.T
	name string
	conn *websocket.Conn
}

func (s *socket) sendBytes(raw []byte) {
	s.t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), replyWait)
	defer cancel()
	if err := s.conn.Write(ctx, websocket.MessageBinary, raw); err != nil {
		s.t.Fatalf("%s: sending: %v", s.name, err)
	}
}

func (s *socket) send(kind byte, connID uint32, payload []byte) {
	s.t.Helper()
	s.sendBytes(envelope(kind, connID, payload))
}

func (s *socket) sendJSON(kind byte, value any) {
	s.t.Helper()
	raw, err := json.Marshal(value)
	if err != nil {
		s.t.Fatal(err)
	}
	s.send(kind, 0, raw)
}

func (s *socket) sendText(text string) {
	s.t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), replyWait)
	defer cancel()
	if err := s.conn.Write(ctx, websocket.MessageText, []byte(text)); err != nil {
		s.t.Fatalf("%s: sending text: %v", s.name, err)
	}
}

func (s *socket) read() (websocket.MessageType, []byte, error) {
	ctx, cancel := context.WithTimeout(context.Background(), replyWait)
	defer cancel()
	return s.conn.Read(ctx)
}

func (s *socket) next() frame {
	s.t.Helper()
	kind, raw, err := s.read()
	if err != nil {
		s.t.Fatalf("%s: waiting %s for a frame: %v", s.name, replyWait, err)
	}
	if kind != websocket.MessageBinary {
		s.t.Fatalf("%s: text frame %q; the contract's only text frames are the heartbeat", s.name, raw)
	}
	if len(raw) < 6 {
		s.t.Fatalf("%s: a %d-byte frame; an envelope is at least 6 bytes", s.name, len(raw))
	}
	if raw[0] != 1 {
		s.t.Fatalf("%s: envelope version %d, want 1", s.name, raw[0])
	}
	return frame{raw[1], binary.BigEndian.Uint32(raw[2:6]), raw[6:]}
}

func (s *socket) expect(kind byte) frame {
	s.t.Helper()
	f := s.next()
	if f.kind != kind {
		s.t.Fatalf("%s: frame type %d (%q), want %d", s.name, f.kind, f.payload, kind)
	}
	return f
}

func (s *socket) expectPresence(connID uint32, online byte) {
	s.t.Helper()
	f := s.expect(presence)
	if f.connID != connID || !bytes.Equal(f.payload, []byte{online}) {
		s.t.Fatalf("%s: presence on conn %d with %v, want conn %d with [%d]", s.name, f.connID, f.payload, connID, online)
	}
}

func (s *socket) expectError(code string) string {
	s.t.Helper()
	f := s.expect(failure)
	if f.connID != 0 {
		s.t.Fatalf("%s: error frame on conn %d, want 0", s.name, f.connID)
	}
	var body struct{ Code, Message string }
	if err := json.Unmarshal(f.payload, &body); err != nil {
		s.t.Fatalf("%s: error payload %q is not JSON: %v", s.name, f.payload, err)
	}
	if body.Code != code || body.Message == "" {
		s.t.Fatalf("%s: error %+v, want code %s with a message", s.name, body, code)
	}
	return body.Message
}

func (s *socket) expectClosed(code int, reason string) {
	s.t.Helper()
	kind, raw, err := s.read()
	if err == nil {
		s.t.Fatalf("%s: message type %v %q, want close %d", s.name, kind, raw, code)
	}
	var closed websocket.CloseError
	if !errors.As(err, &closed) {
		s.t.Fatalf("%s: ended with %v, want close %d", s.name, err, code)
	}
	if int(closed.Code) != code {
		s.t.Fatalf("%s: closed with %d %q, want %d", s.name, closed.Code, closed.Reason, code)
	}
	if reason != "" && closed.Reason != reason {
		s.t.Fatalf("%s: close reason %q, want %q", s.name, closed.Reason, reason)
	}
}

func (r cloudRelay) dial(t *testing.T, name, path string) *socket {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), replyWait)
	defer cancel()
	conn, res, err := websocket.Dial(ctx, "ws"+strings.TrimPrefix(r.base, "http")+path, nil)
	if err != nil {
		status := 0
		if res != nil {
			status = res.StatusCode
		}
		t.Fatalf("%s: dialing %s: status %d: %v", name, path, status, err)
	}
	conn.SetReadLimit(1 << 20)
	t.Cleanup(func() { conn.CloseNow() })
	return &socket{t: t, name: name, conn: conn}
}

type answer struct {
	status int
	body   []byte
}

func (r cloudRelay) request(t *testing.T, method, path string, headers map[string]string, body any) answer {
	t.Helper()
	var reader io.Reader
	switch value := body.(type) {
	case nil:
	case string:
		reader = strings.NewReader(value)
	default:
		raw, err := json.Marshal(value)
		if err != nil {
			t.Fatal(err)
		}
		reader = bytes.NewReader(raw)
	}
	ctx, cancel := context.WithTimeout(context.Background(), replyWait)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, method, r.base+path, reader)
	if err != nil {
		t.Fatal(err)
	}
	if body != nil {
		req.Header.Set("content-type", "application/json")
	}
	for name, value := range headers {
		req.Header.Set(name, value)
	}
	res, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatalf("%s %s: %v", method, path, err)
	}
	defer res.Body.Close()
	raw, err := io.ReadAll(res.Body)
	if err != nil {
		t.Fatalf("%s %s: reading the answer: %v", method, path, err)
	}
	return answer{res.StatusCode, raw}
}

func (a answer) refusedWith(t *testing.T, status int, code string) {
	t.Helper()
	var body struct {
		Error struct{ Code, Message string } `json:"error"`
	}
	if err := json.Unmarshal(a.body, &body); err != nil {
		t.Fatalf("answer %d %q: every HTTP error has a JSON body: %v", a.status, a.body, err)
	}
	if a.status != status || body.Error.Code != code || body.Error.Message == "" {
		t.Fatalf("answer %d %s, want %d %s with a message", a.status, a.body, status, code)
	}
}

func registration(k key, name string) map[string]string {
	return map[string]string{"home_sign_pub": k.pub, "name": name, "sig": k.sign([]byte("attn-cloud/v1 register\n" + k.pub + "\n" + name))}
}

func (r cloudRelay) register(t *testing.T, k key, name string) string {
	t.Helper()
	got := r.request(t, http.MethodPost, "/v1/homes", nil, registration(k, name))
	if got.status != http.StatusOK {
		t.Fatalf("registering: %d %s", got.status, got.body)
	}
	var body struct {
		HomeID string `json:"home_id"`
	}
	if err := json.Unmarshal(got.body, &body); err != nil {
		t.Fatalf("registering: %s: %v", got.body, err)
	}
	return body.HomeID
}

type home struct {
	*socket
	id  string
	key key
}

func (r cloudRelay) newHome(t *testing.T) *home {
	t.Helper()
	k := newKey(t)
	id := r.register(t, k, "Mac")
	return r.connectHome(t, k, id)
}

func (r cloudRelay) connectHome(t *testing.T, k key, id string) *home {
	t.Helper()
	s := r.dial(t, "home", "/v1/homes/"+id+"/home")
	nonce := s.expect(challenge)
	if nonce.connID != 0 || len(nonce.payload) != 32 {
		t.Fatalf("home challenge on conn %d with %d bytes, want conn 0 with a 32-byte nonce", nonce.connID, len(nonce.payload))
	}
	s.send(auth, 0, ed25519.Sign(k.private, append([]byte("attn-cloud/v1 auth home\n"+id+"\n"), nonce.payload...)))
	if got := s.expect(ready); got.connID != 0 || len(got.payload) != 0 {
		t.Fatalf("home ready on conn %d with %d bytes, want conn 0 and empty", got.connID, len(got.payload))
	}
	return &home{s, id, k}
}

func (h *home) applyList(devices ...key) {
	h.t.Helper()
	h.applyPairings(nil, devices...)
}

type pairing struct {
	TokenHash string `json:"token_hash"`
	Until     int64  `json:"until"`
}

// newToken returns a relay token, which is 32 opaque bytes to a Cloud Relay, and the pairing that accepts it until the given time.
func newToken(t *testing.T, until int64) ([]byte, pairing) {
	t.Helper()
	token := make([]byte, 32)
	if _, err := rand.Read(token); err != nil {
		t.Fatal(err)
	}
	hash := sha256.Sum256(token)
	return token, pairing{TokenHash: b64(hash[:]), Until: until}
}

func (h *home) applyPairings(pairings []pairing, devices ...key) {
	h.t.Helper()
	pubs := []string{}
	for _, device := range devices {
		pubs = append(pubs, device.pub)
	}
	h.sendJSON(allowlist, map[string]any{"devices": pubs, "pairings": append([]pairing{}, pairings...)})
	if got := h.expect(allowlist); got.connID != 0 || len(got.payload) != 0 {
		h.t.Fatalf("allowlist answered on conn %d with %q, want conn 0 and empty", got.connID, got.payload)
	}
}

func (h *home) expectOpen(device key) uint32 {
	h.t.Helper()
	f := h.expect(open)
	if b64(f.payload) != device.pub {
		h.t.Fatalf("open names %s, want %s", b64(f.payload), device.pub)
	}
	return f.connID
}

func (h *home) expectClose(connID uint32) {
	h.t.Helper()
	if f := h.expect(closeConn); f.connID != connID || len(f.payload) != 0 {
		h.t.Fatalf("close on conn %d with %q, want conn %d and empty", f.connID, f.payload, connID)
	}
}

func (r cloudRelay) dialDevice(t *testing.T, h *home, k key) *socket {
	t.Helper()
	return r.dial(t, "device", "/v1/homes/"+h.id+"/device?device_sign_pub="+k.pub)
}

// answerChallenge reads the device's challenge and sends its auth frame: the signature, then the token when there is one.
func (s *socket) answerChallenge(h *home, k key, token []byte) {
	s.t.Helper()
	nonce := s.expect(challenge)
	if nonce.connID != 0 || len(nonce.payload) != 32 {
		s.t.Fatalf("device challenge on conn %d with %d bytes, want conn 0 with a 32-byte nonce", nonce.connID, len(nonce.payload))
	}
	s.send(auth, 0, append(ed25519.Sign(k.private, append([]byte("attn-cloud/v1 auth device\n"+h.id+"\n"), nonce.payload...)), token...))
}

// connectDevice leaves the socket after ready, with the presence frame that follows it unread.
func (r cloudRelay) connectDevice(t *testing.T, h *home, k key) (*socket, uint32) {
	t.Helper()
	return r.connectWithToken(t, h, k, nil)
}

func (r cloudRelay) connectWithToken(t *testing.T, h *home, k key, token []byte) (*socket, uint32) {
	t.Helper()
	s := r.dialDevice(t, h, k)
	s.answerChallenge(h, k, token)
	got := s.expect(ready)
	if got.connID == 0 || len(got.payload) != 0 {
		t.Fatalf("device ready on conn %d with %d bytes, want its non-zero conn_id and empty", got.connID, len(got.payload))
	}
	return s, got.connID
}

// pairedDevice connects an allowed device to a connected home, with both sockets' opening frames read.
func (r cloudRelay) pairedDevice(t *testing.T, h *home) (*socket, key, uint32) {
	t.Helper()
	k := newKey(t)
	h.applyList(k)
	s, connID := r.connectDevice(t, h, k)
	s.expectPresence(connID, 1)
	if got := h.expectOpen(k); got != connID {
		t.Fatalf("the home was told conn %d, the device conn %d", got, connID)
	}
	return s, k, connID
}

func (r cloudRelay) version(t *testing.T) {
	got := r.request(t, http.MethodGet, "/v1/version", nil, nil)
	var body struct {
		Commit          string `json:"commit"`
		EnvelopeVersion *int   `json:"envelope_version"`
		PushSilent      *bool  `json:"push_silent"`
	}
	if err := json.Unmarshal(got.body, &body); err != nil || got.status != http.StatusOK || body.Commit == "" || body.EnvelopeVersion == nil || *body.EnvelopeVersion != 1 || body.PushSilent == nil || !*body.PushSilent {
		t.Fatalf("GET /v1/version = %d %s (%v), want 200 with a commit, envelope_version 1, and push_silent true", got.status, got.body, err)
	}
	r.request(t, http.MethodPost, "/v1/version", nil, "{}").refusedWith(t, http.StatusMethodNotAllowed, "method_not_allowed")
}

func (r cloudRelay) routes(t *testing.T) {
	r.request(t, http.MethodGet, "/v1/nothing", nil, nil).refusedWith(t, http.StatusNotFound, "not_found")
	r.request(t, http.MethodGet, "/v1/homes", nil, nil).refusedWith(t, http.StatusMethodNotAllowed, "method_not_allowed")

	unknown := strings.Repeat("a", 26)
	upgrade := map[string]string{"Upgrade": "websocket", "Connection": "Upgrade", "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ==", "Sec-WebSocket-Version": "13"}
	r.request(t, http.MethodGet, "/v1/homes/"+unknown+"/home", upgrade, nil).refusedWith(t, http.StatusNotFound, "unknown_home")
	r.request(t, http.MethodGet, "/v1/homes/"+unknown+"/device?device_sign_pub="+newKey(t).pub, upgrade, nil).refusedWith(t, http.StatusNotFound, "unknown_home")

	k := newKey(t)
	id := r.register(t, k, "Mac")
	r.request(t, http.MethodGet, "/v1/homes/"+id+"/home", nil, nil).refusedWith(t, http.StatusUpgradeRequired, "upgrade_required")
	r.request(t, http.MethodGet, "/v1/homes/"+id+"/device?device_sign_pub="+newKey(t).pub, nil, nil).refusedWith(t, http.StatusUpgradeRequired, "upgrade_required")
}

func (r cloudRelay) registration(t *testing.T) {
	k := newKey(t)
	id := r.register(t, k, "Mac")
	pub, err := base64.RawURLEncoding.DecodeString(k.pub)
	if err != nil {
		t.Fatal(err)
	}
	sum := sha256.Sum256(pub)
	want := strings.ToLower(base32.StdEncoding.WithPadding(base32.NoPadding).EncodeToString(sum[:16]))
	if id != want || !regexp.MustCompile(`^[a-z2-7]{26}$`).MatchString(id) {
		t.Fatalf("home_id %q, want %q: the first 16 bytes of SHA-256(home_sign_pub) in lowercase base32", id, want)
	}
	if again := r.register(t, k, "Renamed Mac"); again != id {
		t.Fatalf("registering the key again gave %q, want the same %q", again, id)
	}

	stranger := newKey(t)
	forged := registration(k, "Mac")
	forged["sig"] = stranger.sign([]byte("attn-cloud/v1 register\n" + k.pub + "\nMac"))
	r.request(t, http.MethodPost, "/v1/homes", nil, forged).refusedWith(t, http.StatusUnauthorized, "bad_signature")

	r.request(t, http.MethodPost, "/v1/homes", nil, "not json").refusedWith(t, http.StatusBadRequest, "bad_request")
	short := registration(k, "Mac")
	short["home_sign_pub"] = b64([]byte("short"))
	r.request(t, http.MethodPost, "/v1/homes", nil, short).refusedWith(t, http.StatusBadRequest, "bad_request")
	r.request(t, http.MethodPost, "/v1/homes", nil, registration(k, "")).refusedWith(t, http.StatusBadRequest, "bad_request")
	r.request(t, http.MethodPost, "/v1/homes", nil, registration(k, strings.Repeat("x", 101))).refusedWith(t, http.StatusBadRequest, "bad_request")
	if id := r.register(t, k, strings.Repeat("x", 100)); id != want {
		t.Fatalf("a 100-character name gave %q, want %q", id, want)
	}
}

func (r cloudRelay) homeAuthentication(t *testing.T) {
	t.Run("a signature from another key closes the socket", func(t *testing.T) {
		k := newKey(t)
		id := r.register(t, k, "Mac")
		s := r.dial(t, "home", "/v1/homes/"+id+"/home")
		nonce := s.expect(challenge)
		s.send(auth, 0, ed25519.Sign(newKey(t).private, append([]byte("attn-cloud/v1 auth home\n"+id+"\n"), nonce.payload...)))
		s.expectClosed(authFailed, "")
	})
	t.Run("a signature over the device prefix closes the socket", func(t *testing.T) {
		k := newKey(t)
		id := r.register(t, k, "Mac")
		s := r.dial(t, "home", "/v1/homes/"+id+"/home")
		nonce := s.expect(challenge)
		s.send(auth, 0, ed25519.Sign(k.private, append([]byte("attn-cloud/v1 auth device\n"+id+"\n"), nonce.payload...)))
		s.expectClosed(authFailed, "")
	})
	t.Run("any other frame before ready closes the socket", func(t *testing.T) {
		k := newKey(t)
		s := r.dial(t, "home", "/v1/homes/"+r.register(t, k, "Mac")+"/home")
		s.expect(challenge)
		s.send(data, 0, []byte("early"))
		s.expectClosed(authFailed, "")
	})
}

func (h *home) dropsWithList(connID uint32, devices ...key) {
	h.t.Helper()
	pubs := []string{}
	for _, device := range devices {
		pubs = append(pubs, device.pub)
	}
	h.sendJSON(allowlist, map[string]any{"devices": pubs})
	h.expectClose(connID)
	h.expect(allowlist)
}

func (r cloudRelay) deviceAdmission(t *testing.T) {
	far := time.Now().Add(time.Hour).UnixMilli()
	past := time.Now().Add(-time.Hour).UnixMilli()

	t.Run("an unknown device gets its upgrade and then 4403, before any frame", func(t *testing.T) {
		h := r.newHome(t)
		h.applyList()
		r.dialDevice(t, h, newKey(t)).expectClosed(notAdmitted, notAdmittedWhy)
	})
	t.Run("a pairing window that has ended admits nobody", func(t *testing.T) {
		h := r.newHome(t)
		_, ended := newToken(t, past)
		h.applyPairings([]pairing{ended})
		r.dialDevice(t, h, newKey(t)).expectClosed(notAdmitted, notAdmittedWhy)
	})
	t.Run("an older home's pairing_open_until admits nobody", func(t *testing.T) {
		h := r.newHome(t)
		h.sendJSON(allowlist, map[string]any{"devices": []string{}, "pairing_open_until": far})
		h.expect(allowlist)
		r.dialDevice(t, h, newKey(t)).expectClosed(notAdmitted, notAdmittedWhy)
	})
	t.Run("an open pairing window admits an unknown device, until a list closes the window", func(t *testing.T) {
		h := r.newHome(t)
		token, live := newToken(t, far)
		h.applyPairings([]pairing{live})
		k := newKey(t)
		s, connID := r.connectWithToken(t, h, k, token)
		s.expectPresence(connID, 1)
		h.expectOpen(k)
		h.dropsWithList(connID)
		s.expectClosed(notAdmitted, notAdmittedWhy)
	})
	t.Run("a device on the list stays when the window closes, and goes when the list drops it", func(t *testing.T) {
		h := r.newHome(t)
		k := newKey(t)
		_, live := newToken(t, far)
		h.applyPairings([]pairing{live}, k)
		s, connID := r.connectDevice(t, h, k)
		s.expectPresence(connID, 1)
		h.expectOpen(k)
		h.applyList(k)
		s.send(data, connID, []byte("still here"))
		if got := h.expect(data); string(got.payload) != "still here" {
			t.Fatalf("the home got %q", got.payload)
		}
		h.dropsWithList(connID)
		s.expectClosed(notAdmitted, notAdmittedWhy)
	})
	t.Run("one device holds several sockets", func(t *testing.T) {
		h := r.newHome(t)
		k := newKey(t)
		h.applyList(k)
		first, firstID := r.connectDevice(t, h, k)
		first.expectPresence(firstID, 1)
		h.expectOpen(k)
		second, secondID := r.connectDevice(t, h, k)
		second.expectPresence(secondID, 1)
		h.expectOpen(k)
		if firstID == secondID {
			t.Fatalf("two open sockets share conn_id %d", firstID)
		}
	})
	t.Run("a malformed device key is refused", func(t *testing.T) {
		h := r.newHome(t)
		upgrade := map[string]string{"Upgrade": "websocket", "Connection": "Upgrade", "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ==", "Sec-WebSocket-Version": "13"}
		r.request(t, http.MethodGet, "/v1/homes/"+h.id+"/device?device_sign_pub=short", upgrade, nil).refusedWith(t, http.StatusBadRequest, "bad_request")
	})
}

func (r cloudRelay) deviceAuthentication(t *testing.T) {
	t.Run("a signature from another key closes the socket", func(t *testing.T) {
		h := r.newHome(t)
		k := newKey(t)
		h.applyList(k)
		s := r.dialDevice(t, h, k)
		nonce := s.expect(challenge)
		s.send(auth, 0, ed25519.Sign(newKey(t).private, append([]byte("attn-cloud/v1 auth device\n"+h.id+"\n"), nonce.payload...)))
		s.expectClosed(authFailed, "")
	})
	t.Run("any other frame before ready closes the socket", func(t *testing.T) {
		h := r.newHome(t)
		k := newKey(t)
		h.applyList(k)
		s := r.dialDevice(t, h, k)
		s.expect(challenge)
		s.send(data, 1, []byte("early"))
		s.expectClosed(authFailed, "")
	})
}

func (r cloudRelay) relayToken(t *testing.T) {
	far := time.Now().Add(time.Hour).UnixMilli()
	past := time.Now().Add(-time.Hour).UnixMilli()

	// expectRefused checks the socket's close, then that the home heard nothing of it: the next open must be this other device's.
	expectRefused := func(t *testing.T, h *home, s *socket, code int, reason string) {
		t.Helper()
		s.expectClosed(code, reason)
		token, live := newToken(t, far)
		h.applyPairings([]pairing{live})
		other := newKey(t)
		r.connectWithToken(t, h, other, token)
		h.expectOpen(other)
	}

	t.Run("a device with a live token reaches the home", func(t *testing.T) {
		h := r.newHome(t)
		token, live := newToken(t, far)
		h.applyPairings([]pairing{live})
		k := newKey(t)
		s, connID := r.connectWithToken(t, h, k, token)
		s.expectPresence(connID, 1)
		if got := h.expectOpen(k); got != connID {
			t.Fatalf("the home was told conn %d, the device conn %d", got, connID)
		}
		s.send(data, connID, []byte("from the phone"))
		if got := h.expect(data); string(got.payload) != "from the phone" {
			t.Fatalf("the home got %q", got.payload)
		}
	})
	t.Run("each of several pairings accepts its own token", func(t *testing.T) {
		h := r.newHome(t)
		firstToken, first := newToken(t, far)
		secondToken, second := newToken(t, far)
		h.applyPairings([]pairing{first, second})
		for _, token := range [][]byte{firstToken, secondToken} {
			k := newKey(t)
			r.connectWithToken(t, h, k, token)
			h.expectOpen(k)
		}
	})
	t.Run("a device with no token gets the upgrade and the challenge, then 4403, and the home hears nothing", func(t *testing.T) {
		h := r.newHome(t)
		_, live := newToken(t, far)
		h.applyPairings([]pairing{live})
		k := newKey(t)
		s := r.dialDevice(t, h, k)
		s.answerChallenge(h, k, nil)
		expectRefused(t, h, s, notAdmitted, noTokenWhy)
	})
	t.Run("a wrong token gets 4403, and the home hears nothing", func(t *testing.T) {
		h := r.newHome(t)
		_, live := newToken(t, far)
		wrong, _ := newToken(t, far)
		h.applyPairings([]pairing{live})
		k := newKey(t)
		s := r.dialDevice(t, h, k)
		s.answerChallenge(h, k, wrong)
		expectRefused(t, h, s, notAdmitted, wrongTokenWhy)
	})
	t.Run("the token of an expired pairing gets 4403 while another pairing is live", func(t *testing.T) {
		h := r.newHome(t)
		expired, ended := newToken(t, past)
		_, live := newToken(t, far)
		h.applyPairings([]pairing{ended, live})
		k := newKey(t)
		s := r.dialDevice(t, h, k)
		s.answerChallenge(h, k, expired)
		expectRefused(t, h, s, notAdmitted, wrongTokenWhy)
	})
	t.Run("only expired pairings admit nobody, before any frame", func(t *testing.T) {
		h := r.newHome(t)
		_, ended := newToken(t, past)
		h.applyPairings([]pairing{ended})
		r.dialDevice(t, h, newKey(t)).expectClosed(notAdmitted, notAdmittedWhy)
	})
	t.Run("a good token does not excuse a bad signature", func(t *testing.T) {
		h := r.newHome(t)
		token, live := newToken(t, far)
		h.applyPairings([]pairing{live})
		k := newKey(t)
		s := r.dialDevice(t, h, k)
		s.answerChallenge(h, newKey(t), token)
		expectRefused(t, h, s, authFailed, "")
	})
	t.Run("a payload of any other length closes the socket", func(t *testing.T) {
		h := r.newHome(t)
		token, live := newToken(t, far)
		h.applyPairings([]pairing{live})
		k := newKey(t)
		s := r.dialDevice(t, h, k)
		s.answerChallenge(h, k, token[:31])
		expectRefused(t, h, s, authFailed, "")
	})
	t.Run("a known device connects with or without a token, and with a stale one", func(t *testing.T) {
		h := r.newHome(t)
		token, live := newToken(t, far)
		stale, ended := newToken(t, past)
		k := newKey(t)
		for _, list := range [][]pairing{{live}, {ended}, {}} {
			h.applyPairings(list, k)
			for _, sent := range [][]byte{nil, token, stale} {
				s, connID := r.connectWithToken(t, h, k, sent)
				s.expectPresence(connID, 1)
				h.expectOpen(k)
			}
		}
	})
	t.Run("a device admitted by a token goes when the pairing leaves the list, and stays once the list names it", func(t *testing.T) {
		h := r.newHome(t)
		token, live := newToken(t, far)
		h.applyPairings([]pairing{live})
		dropped := newKey(t)
		s, connID := r.connectWithToken(t, h, dropped, token)
		s.expectPresence(connID, 1)
		h.expectOpen(dropped)
		h.sendJSON(allowlist, map[string]any{"devices": []string{}, "pairings": []pairing{}})
		h.expectClose(connID)
		h.expect(allowlist)
		s.expectClosed(notAdmitted, notAdmittedWhy)

		h.applyPairings([]pairing{live})
		kept := newKey(t)
		s, connID = r.connectWithToken(t, h, kept, token)
		s.expectPresence(connID, 1)
		h.expectOpen(kept)
		h.applyPairings(nil, kept)
		s.send(data, connID, []byte("still here"))
		if got := h.expect(data); string(got.payload) != "still here" {
			t.Fatalf("the home got %q", got.payload)
		}
	})
	t.Run("closing one pairing drops the device it admitted and keeps the other's", func(t *testing.T) {
		h := r.newHome(t)
		firstToken, first := newToken(t, far)
		secondToken, second := newToken(t, far)
		h.applyPairings([]pairing{first, second})
		goesKey := newKey(t)
		gone, goneID := r.connectWithToken(t, h, goesKey, firstToken)
		gone.expectPresence(goneID, 1)
		h.expectOpen(goesKey)
		staysKey := newKey(t)
		stays, staysID := r.connectWithToken(t, h, staysKey, secondToken)
		stays.expectPresence(staysID, 1)
		h.expectOpen(staysKey)
		h.sendJSON(allowlist, map[string]any{"devices": []string{}, "pairings": []pairing{second}})
		h.expectClose(goneID)
		h.expect(allowlist)
		gone.expectClosed(notAdmitted, notAdmittedWhy)
		stays.send(data, staysID, []byte("still here"))
		if got := h.expect(data); string(got.payload) != "still here" {
			t.Fatalf("the home got %q", got.payload)
		}
	})
	t.Run("a revoked device goes even while another device's pairing is open", func(t *testing.T) {
		h := r.newHome(t)
		_, live := newToken(t, far)
		k := newKey(t)
		h.applyPairings([]pairing{live}, k)
		s, connID := r.connectDevice(t, h, k)
		s.expectPresence(connID, 1)
		h.expectOpen(k)
		h.sendJSON(allowlist, map[string]any{"devices": []string{}, "pairings": []pairing{live}})
		h.expectClose(connID)
		h.expect(allowlist)
		s.expectClosed(notAdmitted, notAdmittedWhy)
	})
	t.Run("a socket waiting at its challenge goes when the last window closes", func(t *testing.T) {
		h := r.newHome(t)
		_, live := newToken(t, far)
		h.applyPairings([]pairing{live})
		s := r.dialDevice(t, h, newKey(t))
		s.expect(challenge)
		h.applyPairings(nil)
		s.expectClosed(notAdmitted, notAdmittedWhy)
	})
	t.Run("an older home's pairing_open_until beside a live pairing excuses no device from its token", func(t *testing.T) {
		h := r.newHome(t)
		_, live := newToken(t, far)
		h.sendJSON(allowlist, map[string]any{"devices": []string{}, "pairing_open_until": far, "pairings": []pairing{live}})
		h.expect(allowlist)
		k := newKey(t)
		s := r.dialDevice(t, h, k)
		s.answerChallenge(h, k, nil)
		expectRefused(t, h, s, notAdmitted, noTokenWhy)
	})
	t.Run("a home's auth frame carries no token", func(t *testing.T) {
		k := newKey(t)
		id := r.register(t, k, "Mac")
		token, _ := newToken(t, far)
		s := r.dial(t, "home", "/v1/homes/"+id+"/home")
		nonce := s.expect(challenge)
		s.send(auth, 0, append(ed25519.Sign(k.private, append([]byte("attn-cloud/v1 auth home\n"+id+"\n"), nonce.payload...)), token...))
		s.expectClosed(authFailed, "")
	})
}

func (r cloudRelay) routing(t *testing.T) {
	h := r.newHome(t)
	device, _, connID := r.pairedDevice(t, h)
	opaque := []byte{0, 1, 2, 0xfe, 0xff}

	device.send(data, connID, opaque)
	if got := h.expect(data); got.connID != connID || !bytes.Equal(got.payload, opaque) {
		t.Fatalf("the home got conn %d %v, want conn %d %v", got.connID, got.payload, connID, opaque)
	}
	h.send(data, connID, opaque)
	if got := device.expect(data); got.connID != connID || !bytes.Equal(got.payload, opaque) {
		t.Fatalf("the device got conn %d %v, want conn %d %v", got.connID, got.payload, connID, opaque)
	}
	large := bytes.Repeat([]byte{7}, 64<<10)
	h.send(data, connID, large)
	if got := device.expect(data); !bytes.Equal(got.payload, large) {
		t.Fatalf("a 64 KiB frame reached the device as %d bytes", len(got.payload))
	}

	h.send(data, connID+1000, opaque)
	h.expectClose(connID + 1000)

	device.send(data, connID+1000, opaque)
	device.expectClosed(badFrame, "")
	h.expectClose(connID)
}

func (r cloudRelay) closing(t *testing.T) {
	t.Run("the home closes a device with 4000", func(t *testing.T) {
		h := r.newHome(t)
		device, _, connID := r.pairedDevice(t, h)
		h.send(closeConn, connID, nil)
		device.expectClosed(closedByHome, "")
	})
	t.Run("the home hears when a device goes", func(t *testing.T) {
		h := r.newHome(t)
		device, _, connID := r.pairedDevice(t, h)
		device.conn.Close(websocket.StatusNormalClosure, "")
		h.expectClose(connID)
	})
}

func (r cloudRelay) presenceChanges(t *testing.T) {
	k := newKey(t)
	id := r.register(t, k, "Mac")
	h := r.connectHome(t, k, id)
	device, phone, connID := r.pairedDevice(t, h)

	h.conn.Close(websocket.StatusNormalClosure, "")
	device.expectPresence(connID, 0)

	device.send(data, connID, []byte("into the void"))
	device.expectPresence(connID, 0)

	h = r.connectHome(t, k, id)
	if got := h.expectOpen(phone); got != connID {
		t.Fatalf("the returning home was told conn %d, want %d", got, connID)
	}
	device.expectPresence(connID, 1)

	h.conn.Close(websocket.StatusNormalClosure, "")
	device.expectPresence(connID, 0)
	second, secondID := r.connectDevice(t, h, phone)
	second.expectPresence(secondID, 0)
}

func (r cloudRelay) replacement(t *testing.T) {
	k := newKey(t)
	id := r.register(t, k, "Mac")
	older := r.connectHome(t, k, id)
	device, phone, connID := r.pairedDevice(t, older)

	newer := r.connectHome(t, k, id)
	older.expectClosed(replacedByNew, "")
	if got := newer.expectOpen(phone); got != connID {
		t.Fatalf("the newer home was told conn %d, want %d", got, connID)
	}
	device.expectPresence(connID, 1)
	device.send(data, connID, []byte("to the newer home"))
	if got := newer.expect(data); string(got.payload) != "to the newer home" {
		t.Fatalf("the newer home got %q", got.payload)
	}
}

func (r cloudRelay) frames(t *testing.T) {
	t.Run("a frame shorter than the header closes the socket", func(t *testing.T) {
		h := r.newHome(t)
		h.sendBytes([]byte{1, data})
		h.expectClosed(badFrame, "")
	})
	t.Run("another envelope version closes the socket and names both versions", func(t *testing.T) {
		h := r.newHome(t)
		h.sendBytes([]byte{2, data, 0, 0, 0, 1})
		h.expectClosed(badFrame, "envelope version 2 unsupported; relay speaks 1")
	})
	t.Run("a frame type the Cloud Relay does not take from a home is an error, and the socket stays", func(t *testing.T) {
		h := r.newHome(t)
		h.send(presence, 0, []byte{1})
		h.expectError("unsupported_type")
		h.applyList()
	})
	t.Run("a device sends only data frames", func(t *testing.T) {
		h := r.newHome(t)
		device, phone, connID := r.pairedDevice(t, h)
		device.sendJSON(push, map[string]string{"device": phone.pub, "ciphertext": "AQ", "collapse_id": "c"})
		device.expectError("unsupported_type")
		device.send(data, connID, []byte("still open"))
		h.expect(data)
	})
}

func (r cloudRelay) heartbeat(t *testing.T) {
	h := r.newHome(t)
	device, _, _ := r.pairedDevice(t, h)
	for name, s := range map[string]*socket{"home": h.socket, "device": device} {
		s.sendText("ping")
		kind, raw, err := s.read()
		if err != nil || kind != websocket.MessageText || string(raw) != "pong" {
			t.Fatalf("%s: ping answered with %v %q (%v), want the text frame pong", name, kind, raw, err)
		}
	}
	h.sendText("hello")
	h.expectError("text_frame")
}

func (r cloudRelay) allowlists(t *testing.T) {
	h := r.newHome(t)
	send := func(body string) { h.send(allowlist, 0, []byte(body)) }

	send("not json")
	h.expectError("bad_allowlist")
	send(`{"devices":"nobody"}`)
	h.expectError("bad_allowlist")
	send(`{"devices":["short"]}`)
	h.expectError("bad_allowlist")
	send(`{"devices":[],"pairings":"none"}`)
	h.expectError("bad_allowlist")
	send(`{"devices":[],"pairings":[{"token_hash":"short","until":1}]}`)
	h.expectError("bad_allowlist")
	_, good := newToken(t, 1)
	send(`{"devices":[],"pairings":[{"token_hash":"` + good.TokenHash + `","until":"soon"}]}`)
	h.expectError("bad_allowlist")

	tooMany := make([]pairing, pairingsLimit+1)
	for i := range tooMany {
		tooMany[i] = good
	}
	h.sendJSON(allowlist, map[string]any{"devices": []string{}, "pairings": tooMany})
	wantPairings := fmt.Sprintf("allowlist has %d pairings; the limit is %d", pairingsLimit+1, pairingsLimit)
	if message := h.expectError("bad_allowlist"); !strings.Contains(message, wantPairings) {
		t.Fatalf("the refusal says %q, want it to name %q", message, wantPairings)
	}
	h.applyPairings(tooMany[:pairingsLimit])

	for _, noWindows := range []string{`{"devices":[]}`, `{"devices":[],"pairings":null}`} {
		send(noWindows)
		h.expect(allowlist)
		r.dialDevice(t, h, newKey(t)).expectClosed(notAdmitted, notAdmittedWhy)
	}

	pubs := make([]string, allowlistLimit+1)
	for i := range pubs {
		raw := make([]byte, 32)
		binary.BigEndian.PutUint32(raw, uint32(i))
		pubs[i] = b64(raw)
	}
	h.sendJSON(allowlist, map[string]any{"devices": pubs})
	want := fmt.Sprintf("allowlist has %d devices; the limit is %d", allowlistLimit+1, allowlistLimit)
	if message := h.expectError("bad_allowlist"); !strings.Contains(message, want) {
		t.Fatalf("the refusal says %q, want it to name %q", message, want)
	}
	h.sendJSON(allowlist, map[string]any{"devices": pubs[:allowlistLimit]})
	h.expect(allowlist)

	k := newKey(t)
	h.applyList(k)
	again, connID := r.connectDevice(t, h, k)
	again.expectPresence(connID, 1)
	h.expectOpen(k)
	h.send(allowlist, 0, []byte("not json"))
	h.expectError("bad_allowlist")
	again.send(data, connID, []byte("a refused list changed nothing"))
	if got := h.expect(data); string(got.payload) != "a refused list changed nothing" {
		t.Fatalf("the home got %q", got.payload)
	}
}

func tokenBody(homeID string, device key, environment, token string) map[string]string {
	return map[string]string{
		"device_sign_pub": device.pub, "platform": "apns", "environment": environment, "token": token,
		"sig": device.sign([]byte("attn-cloud/v1 push-token\n" + homeID + "\n" + device.pub + "\n" + environment + "\n" + token)),
	}
}

func fcmTokenBody(homeID string, device key, token string) map[string]string {
	return map[string]string{
		"device_sign_pub": device.pub, "platform": "fcm", "token": token,
		"sig": device.sign([]byte("attn-cloud/v1 push-token\n" + homeID + "\n" + device.pub + "\nfcm\n" + token)),
	}
}

func (r cloudRelay) pushTokens(t *testing.T) {
	h := r.newHome(t)
	path := "/v1/homes/" + h.id + "/push-token"
	phone := newKey(t)

	_, live := newToken(t, time.Now().Add(time.Hour).UnixMilli())
	h.applyPairings([]pairing{live})
	r.request(t, http.MethodPost, path, nil, tokenBody(h.id, phone, "sandbox", pushToken)).refusedWith(t, http.StatusForbidden, "device_not_allowed")

	h.applyList(phone)
	for _, environment := range []string{"sandbox", "production"} {
		got := r.request(t, http.MethodPost, path, nil, tokenBody(h.id, phone, environment, pushToken))
		if got.status != http.StatusOK || strings.TrimSpace(string(got.body)) != "{}" {
			t.Fatalf("registering a %s token: %d %s, want 200 {}", environment, got.status, got.body)
		}
	}

	forged := tokenBody(h.id, phone, "sandbox", pushToken)
	forged["sig"] = newKey(t).sign([]byte("attn-cloud/v1 push-token\n" + h.id + "\n" + phone.pub + "\nsandbox\n" + pushToken))
	r.request(t, http.MethodPost, path, nil, forged).refusedWith(t, http.StatusUnauthorized, "bad_signature")

	r.request(t, http.MethodPost, path, nil, "not json").refusedWith(t, http.StatusBadRequest, "bad_request")
	r.request(t, http.MethodPost, path, nil, tokenBody(h.id, phone, "staging", pushToken)).refusedWith(t, http.StatusBadRequest, "bad_request")
	r.request(t, http.MethodPost, path, nil, tokenBody(h.id, phone, "sandbox", "NOT HEX")).refusedWith(t, http.StatusBadRequest, "bad_request")
	r.request(t, http.MethodPost, path, nil, tokenBody(h.id, phone, "sandbox", "aabb")).refusedWith(t, http.StatusBadRequest, "bad_request")
	wrongPlatform := tokenBody(h.id, phone, "sandbox", pushToken)
	wrongPlatform["platform"] = "webpush"
	r.request(t, http.MethodPost, path, nil, wrongPlatform).refusedWith(t, http.StatusBadRequest, "bad_request")

	if got := r.request(t, http.MethodPost, path, nil, fcmTokenBody(h.id, phone, fcmToken)); got.status != http.StatusOK || strings.TrimSpace(string(got.body)) != "{}" {
		t.Fatalf("registering an fcm token: %d %s, want 200 {}", got.status, got.body)
	}
	withEnvironment := fcmTokenBody(h.id, phone, fcmToken)
	withEnvironment["environment"] = "production"
	r.request(t, http.MethodPost, path, nil, withEnvironment).refusedWith(t, http.StatusBadRequest, "bad_request")
	signedAsApns := fcmTokenBody(h.id, phone, fcmToken)
	signedAsApns["sig"] = phone.sign([]byte("attn-cloud/v1 push-token\n" + h.id + "\n" + phone.pub + "\nproduction\n" + fcmToken))
	r.request(t, http.MethodPost, path, nil, signedAsApns).refusedWith(t, http.StatusUnauthorized, "bad_signature")
	r.request(t, http.MethodPost, path, nil, fcmTokenBody(h.id, phone, "not an fcm token, it has spaces")).refusedWith(t, http.StatusBadRequest, "bad_request")
	r.request(t, http.MethodPost, path, nil, fcmTokenBody(h.id, phone, "tooShort:APA91b")).refusedWith(t, http.StatusBadRequest, "bad_request")
	r.request(t, http.MethodPost, path, nil, fcmTokenBody(h.id, phone, strings.Repeat("a", 4097))).refusedWith(t, http.StatusBadRequest, "bad_request")

	unknown := strings.Repeat("a", 26)
	r.request(t, http.MethodPost, "/v1/homes/"+unknown+"/push-token", nil, tokenBody(unknown, phone, "sandbox", pushToken)).refusedWith(t, http.StatusNotFound, "unknown_home")
	r.request(t, http.MethodGet, path, nil, nil).refusedWith(t, http.StatusMethodNotAllowed, "method_not_allowed")
}

func (r cloudRelay) pushFrames(t *testing.T) {
	h := r.newHome(t)
	phone := newKey(t)
	h.applyList(phone)
	send := func(device key, ciphertext, collapseID string) {
		h.sendJSON(push, map[string]string{"device": device.pub, "ciphertext": ciphertext, "collapse_id": collapseID})
	}

	h.send(push, 0, []byte("not json"))
	h.expectError("bad_push")
	send(phone, "", "c")
	h.expectError("bad_push")
	send(phone, "not+base64url", "c")
	h.expectError("bad_push")
	send(phone, "AQ", "")
	h.expectError("bad_push")
	send(phone, "AQ", strings.Repeat("c", 65))
	h.expectError("bad_push")
	h.sendJSON(push, map[string]any{"device": phone.pub, "ciphertext": "AQ", "collapse_id": "c", "silent": "yes"})
	h.expectError("bad_push")

	send(newKey(t), "AQ", "c")
	h.expectError("push_refused")
	send(phone, "AQ", "c")
	h.expectError("push_no_token")
	h.sendJSON(push, map[string]any{"device": phone.pub, "ciphertext": "AQ", "collapse_id": "c", "silent": true})
	h.expectError("push_no_token")
	h.sendJSON(push, map[string]any{"device": phone.pub, "ciphertext": "AQ", "collapse_id": "c", "silent": false})
	h.expectError("push_no_token")

	got := r.request(t, http.MethodPost, "/v1/homes/"+h.id+"/push-token", nil, tokenBody(h.id, phone, "sandbox", pushToken))
	if got.status != http.StatusOK {
		t.Fatalf("registering a token: %d %s", got.status, got.body)
	}
	h.applyList()
	h.applyList(phone)
	send(phone, "AQ", "c")
	h.expectError("push_no_token")

	got = r.request(t, http.MethodPost, "/v1/homes/"+h.id+"/push-token", nil, fcmTokenBody(h.id, phone, fcmToken))
	if got.status != http.StatusOK {
		t.Fatalf("registering an fcm token: %d %s", got.status, got.body)
	}
	h.applyList()
	h.applyList(phone)
	send(phone, "AQ", "c")
	h.expectError("push_no_token")
}

func (r cloudRelay) newHomeLimit(t *testing.T) {
	known := newKey(t)
	id := r.register(t, known, "Mac")
	for range newHomesLimit {
		got := r.request(t, http.MethodPost, "/v1/homes", nil, registration(newKey(t), "Mac"))
		if got.status == http.StatusOK {
			continue
		}
		got.refusedWith(t, http.StatusTooManyRequests, "registration_limited")
		if want := fmt.Sprintf("the limit is %d", newHomesLimit); !strings.Contains(string(got.body), want) {
			t.Fatalf("the refusal says %s, want it to name %q", got.body, want)
		}
		if again := r.register(t, known, "Mac"); again != id {
			t.Fatalf("a key that has a Cloud Relay registered as %q, want %q", again, id)
		}
		return
	}
	t.Fatalf("%d more new homes registered with no refusal, past the contract's limit of %d a day", newHomesLimit, newHomesLimit)
}
