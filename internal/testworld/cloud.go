package testworld

import (
	"bufio"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base32"
	"encoding/base64"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"regexp"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"nhooyr.io/websocket"
)

// A stand-in Cloud Relay, as docs/internal/cloud-relay-contract.md specifies it; internal/cloudlink/cloudrelaytest holds it to that.

const (
	frameChallenge = 1
	frameAuth      = 2
	frameReady     = 3
	frameOpen      = 4
	frameData      = 5
	frameClose     = 6
	frameAllowlist = 7
	framePresence  = 8
	frameError     = 9
	framePush      = 10

	notAdmittedReason = "device is not on the home's allowlist and no pairing window is open"
	noTokenReason     = "pairing needs a relay token; update the attn app"
	wrongTokenReason  = "relay token matches no open pairing"
	maxAllowlist      = 1000
	maxPairings       = 100
	maxNewHomes       = 100
)

type Cloud struct {
	t          testing.TB
	URL        string
	HomeURL    string
	proxy      *cutProxy
	cloudRelay *fakeCloudRelay
}

// Push is a push frame the home sent the Cloud Relay, which the real Cloud would hand to APNs.
type Push struct {
	Device     string `json:"device"`
	Ciphertext string `json:"ciphertext"`
	CollapseID string `json:"collapse_id"`
	Silent     bool   `json:"silent,omitempty"`
}

func StartCloud(t testing.TB) *Cloud {
	t.Helper()
	cloudRelay := strings.TrimRight(os.Getenv("ATTN_TEST_CLOUD_URL"), "/")
	var fake *fakeCloudRelay
	if cloudRelay == "" {
		fake = newFakeCloudRelay()
		server := httptest.NewServer(fake.handler())
		t.Cleanup(server.Close)
		cloudRelay = server.URL
	}
	target, err := url.Parse(cloudRelay)
	if err != nil {
		t.Fatal(err)
	}
	proxy := startCutProxy(t, target.Host)
	return &Cloud{t: t, URL: cloudRelay, HomeURL: "http://" + proxy.addr, proxy: proxy, cloudRelay: fake}
}

// Pushes yields the push frames the Cloud Relay accepted, in order. A push needs a registered token: see PhoneSocket.RegisterForPush. A real Cloud hands them to APNs instead, so a test
// that reads them skips under ATTN_TEST_CLOUD_URL.
func (c *Cloud) Pushes() <-chan Push {
	if c.cloudRelay == nil {
		c.t.Skip("pushes are visible only through the fake Cloud Relay; this run uses ATTN_TEST_CLOUD_URL")
	}
	return c.cloudRelay.pushes
}

// SetPushSilent configures whether the stand-in Cloud Relay advertises push_silent on GET /v1/version.
func (c *Cloud) SetPushSilent(enabled bool) {
	if c.cloudRelay == nil {
		c.t.Skip("push_silent simulation is only available through the fake Cloud Relay; this run uses ATTN_TEST_CLOUD_URL")
	}
	c.cloudRelay.mu.Lock()
	c.cloudRelay.pushSilent = enabled
	c.cloudRelay.mu.Unlock()
}

// HoldAllowlists has the Cloud Relay take each allowlist a home sends without applying or answering it, as a relay
// that has not caught up yet, until release applies the last one.
func (c *Cloud) HoldAllowlists() (release func()) {
	if c.cloudRelay == nil {
		c.t.Skip("holding allowlists is only available through the fake Cloud Relay; this run uses ATTN_TEST_CLOUD_URL")
	}
	r := c.cloudRelay
	r.mu.Lock()
	r.holdLists = true
	r.mu.Unlock()
	return func() {
		r.mu.Lock()
		defer r.mu.Unlock()
		r.holdLists = false
		for _, h := range r.homes {
			if h.heldList != nil && h.home != nil {
				r.applyAllowlist(context.Background(), h, h.heldList)
			}
			h.heldList = nil
		}
	}
}

func (c *Cloud) Dials() <-chan struct{} { return c.proxy.dials }

func (c *Cloud) Cut() int { return c.proxy.cut() }

// Outage cuts the home's connections and refuses new ones until the returned function runs.
func (c *Cloud) Outage() (restore func()) { return c.proxy.outage() }

// Stall holds everything the home sends the Cloud Relay, as an uplink that stopped moving does, until the returned
// function runs. What the Cloud Relay sends the home still arrives.
func (c *Cloud) Stall() (resume func()) {
	c.proxy.uplink.Lock()
	return sync.OnceFunc(c.proxy.uplink.Unlock)
}

func (c *Cloud) Open() int { return c.proxy.open() }

// MostOpen is the most home links, the home's WebSocket to the Cloud Relay, that were ever open at once. A
// registration request is no link, though it can still be closing as the link it registers for opens.
func (c *Cloud) MostOpen() int {
	c.proxy.mu.Lock()
	defer c.proxy.mu.Unlock()
	return c.proxy.most
}

// Connections lists every home connection the proxy carried, one line each: when it opened and closed, and the
// request it began with.
func (c *Cloud) Connections() string {
	c.proxy.mu.Lock()
	defer c.proxy.mu.Unlock()
	var lines []string
	for _, conn := range c.proxy.history {
		closed := "open"
		if !conn.closed.IsZero() {
			closed = conn.closed.Format("15:04:05.000000")
		}
		lines = append(lines, conn.opened.Format("15:04:05.000000")+" to "+closed+" "+conn.request)
	}
	return strings.Join(lines, "\n")
}

func (c *Cloud) Closed() <-chan struct{} { return c.proxy.closed }

type cutProxy struct {
	addr    string
	target  string
	dials   chan struct{}
	closed  chan struct{}
	uplink  sync.RWMutex
	mu      sync.Mutex
	down    bool
	conns   map[net.Conn]net.Conn
	most    int
	links   int
	history []*proxiedConn
}

type proxiedConn struct {
	request        string
	link           bool
	opened, closed time.Time
}

func startCutProxy(t testing.TB, target string) *cutProxy {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	p := &cutProxy{addr: listener.Addr().String(), target: target, dials: make(chan struct{}, 64), closed: make(chan struct{}, 64), conns: map[net.Conn]net.Conn{}}
	t.Cleanup(func() {
		listener.Close()
		p.cut()
	})
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			go p.serve(conn)
		}
	}()
	return p
}

func (p *cutProxy) serve(home net.Conn) {
	p.mu.Lock()
	down := p.down
	p.mu.Unlock()
	if down {
		home.Close()
		return
	}
	fromHome := bufio.NewReader(home)
	request, err := fromHome.ReadString('\n')
	if err != nil {
		home.Close()
		return
	}
	cloud, err := net.Dial("tcp", p.target)
	if err != nil {
		home.Close()
		return
	}
	if _, err := io.WriteString(cloud, request); err != nil {
		home.Close()
		cloud.Close()
		return
	}
	carried := &proxiedConn{request: strings.TrimSpace(request), opened: time.Now(), link: strings.Contains(request, "/home ")}
	p.mu.Lock()
	p.conns[home] = cloud
	if carried.link {
		p.links++
		p.most = max(p.most, p.links)
	}
	p.history = append(p.history, carried)
	p.mu.Unlock()
	p.dials <- struct{}{}
	done := make(chan struct{}, 2)
	go func() { io.Copy(uplink{cloud, &p.uplink}, fromHome); done <- struct{}{} }()
	go func() { io.Copy(home, cloud); done <- struct{}{} }()
	<-done
	home.Close()
	cloud.Close()
	p.mu.Lock()
	_, tracked := p.conns[home]
	delete(p.conns, home)
	carried.closed = time.Now()
	if carried.link {
		p.links--
	}
	p.mu.Unlock()
	if tracked {
		p.closed <- struct{}{}
	}
}

type uplink struct {
	to    io.Writer
	moves *sync.RWMutex
}

func (u uplink) Write(data []byte) (int, error) {
	u.moves.RLock()
	defer u.moves.RUnlock()
	return u.to.Write(data)
}

func (p *cutProxy) cut() int {
	p.mu.Lock()
	conns := p.conns
	p.conns = map[net.Conn]net.Conn{}
	p.mu.Unlock()
	for home, cloud := range conns {
		home.Close()
		cloud.Close()
	}
	return len(conns)
}

func (p *cutProxy) outage() func() {
	p.mu.Lock()
	p.down = true
	p.mu.Unlock()
	p.cut()
	return func() {
		p.mu.Lock()
		p.down = false
		p.mu.Unlock()
	}
}

func (p *cutProxy) open() int {
	p.mu.Lock()
	defer p.mu.Unlock()
	return len(p.conns)
}

func b64(data []byte) string { return base64.RawURLEncoding.EncodeToString(data) }

func keyID(pub []byte) string {
	sum := sha256.Sum256(pub)
	return strings.ToLower(base32.StdEncoding.WithPadding(base32.NoPadding).EncodeToString(sum[:16]))
}

func encodeEnvelope(kind byte, connID uint32, payload []byte) []byte {
	out := make([]byte, 6+len(payload))
	out[0], out[1] = 1, kind
	binary.BigEndian.PutUint32(out[2:6], connID)
	copy(out[6:], payload)
	return out
}

type envelope struct {
	kind    byte
	connID  uint32
	payload []byte
}

func decodeEnvelope(data []byte) (envelope, error) {
	if len(data) < 6 || data[0] != 1 {
		return envelope{}, errors.New("malformed envelope")
	}
	return envelope{kind: data[1], connID: binary.BigEndian.Uint32(data[2:6]), payload: data[6:]}, nil
}

type fakeCloudRelay struct {
	mu         sync.Mutex
	homes      map[string]*fakeHome
	pushes     chan Push
	pushSilent bool
	holdLists  bool
}

type fakeHome struct {
	signPub     ed25519.PublicKey
	home        *websocket.Conn
	devices     map[uint32]*fakeDevice
	challenged  map[*websocket.Conn]string
	allowed     []string
	pairings    []fakePairing
	nextConn    uint32
	tokens      map[string]string
	listApplied chan struct{}
	heldList    []byte
}

type fakePairing struct {
	TokenHash *string `json:"token_hash"`
	Until     *int64  `json:"until"`
}

type fakeDevice struct {
	conn      *websocket.Conn
	signPub   string
	tokenHash string
}

func newFakeCloudRelay() *fakeCloudRelay {
	return &fakeCloudRelay{homes: map[string]*fakeHome{}, pushes: make(chan Push, 64), pushSilent: true}
}

func (r *fakeCloudRelay) handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("/v1/version", r.version)
	mux.HandleFunc("/v1/homes", r.register)
	mux.HandleFunc("/v1/homes/{id}/home", r.serveHome)
	mux.HandleFunc("/v1/homes/{id}/device", r.serveDevice)
	mux.HandleFunc("/v1/homes/{id}/push-token", r.registerPushToken)
	mux.HandleFunc("/", func(w http.ResponseWriter, req *http.Request) {
		cloudRefusal(w, 404, "not_found", "no route for "+req.Method+" "+req.URL.Path)
	})
	return mux
}

func cloudRefusal(w http.ResponseWriter, status int, code, message string) {
	w.Header().Set("content-type", "application/json")
	w.WriteHeader(status)
	json.NewEncoder(w).Encode(map[string]any{"error": map[string]string{"code": code, "message": message}})
}

func decodeKey(text string) (ed25519.PublicKey, bool) {
	raw, err := base64.RawURLEncoding.DecodeString(text)
	return raw, err == nil && len(raw) == ed25519.PublicKeySize
}

func (r *fakeCloudRelay) version(w http.ResponseWriter, req *http.Request) {
	if req.Method != http.MethodGet {
		cloudRefusal(w, 405, "method_not_allowed", "use GET /v1/version")
		return
	}
	r.mu.Lock()
	pushSilent := r.pushSilent
	r.mu.Unlock()
	body := map[string]any{"commit": "stand-in", "envelope_version": 1}
	if pushSilent {
		body["push_silent"] = true
	}
	json.NewEncoder(w).Encode(body)
}

func (r *fakeCloudRelay) register(w http.ResponseWriter, req *http.Request) {
	if req.Method != http.MethodPost {
		cloudRefusal(w, 405, "method_not_allowed", "use POST /v1/homes")
		return
	}
	var body struct {
		HomeSignPub string `json:"home_sign_pub"`
		Name        string `json:"name"`
		Sig         string `json:"sig"`
	}
	if json.NewDecoder(req.Body).Decode(&body) != nil {
		cloudRefusal(w, 400, "bad_request", "body must be JSON: {home_sign_pub, name, sig}")
		return
	}
	pub, ok := decodeKey(body.HomeSignPub)
	if !ok {
		cloudRefusal(w, 400, "bad_request", "home_sign_pub must be a 32-byte Ed25519 key, base64url")
		return
	}
	if length := len([]rune(body.Name)); length < 1 || length > 100 {
		cloudRefusal(w, 400, "bad_request", fmt.Sprintf("name must be 1 to 100 characters; got %d", length))
		return
	}
	sig, err := base64.RawURLEncoding.DecodeString(body.Sig)
	if err != nil || !ed25519.Verify(pub, []byte("attn-cloud/v1 register\n"+body.HomeSignPub+"\n"+body.Name), sig) {
		cloudRefusal(w, 401, "bad_signature", "registration signature does not verify")
		return
	}
	id := keyID(pub)
	r.mu.Lock()
	if r.homes[id] == nil && len(r.homes) >= maxNewHomes {
		r.mu.Unlock()
		cloudRefusal(w, 429, "registration_limited", fmt.Sprintf("%d new relays today, the limit is %d; try after 00:00 UTC", len(r.homes), maxNewHomes))
		return
	}
	if r.homes[id] == nil {
		r.homes[id] = &fakeHome{signPub: pub, devices: map[uint32]*fakeDevice{}, challenged: map[*websocket.Conn]string{}, tokens: map[string]string{}, listApplied: make(chan struct{})}
	}
	r.mu.Unlock()
	json.NewEncoder(w).Encode(map[string]string{"home_id": id})
}

func (r *fakeCloudRelay) lookup(id string) *fakeHome {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.homes[id]
}

// authenticate returns the auth frame's payload, once its signature verifies.
func authenticate(ctx context.Context, conn *websocket.Conn, prefix string, pub ed25519.PublicKey, sizes ...int) ([]byte, bool) {
	nonce := make([]byte, 32)
	rand.Read(nonce)
	if conn.Write(ctx, websocket.MessageBinary, encodeEnvelope(frameChallenge, 0, nonce)) != nil {
		return nil, false
	}
	_, data, err := conn.Read(ctx)
	if err != nil {
		return nil, false
	}
	f, err := decodeEnvelope(data)
	if err != nil || f.kind != frameAuth || !slices.Contains(sizes, len(f.payload)) || !ed25519.Verify(pub, append([]byte(prefix), nonce...), f.payload[:ed25519.SignatureSize]) {
		conn.Close(4401, "authentication failed")
		return nil, false
	}
	return f.payload, true
}

func isUpgrade(req *http.Request) bool {
	return strings.EqualFold(req.Header.Get("Upgrade"), "websocket")
}

func (r *fakeCloudRelay) serveHome(w http.ResponseWriter, req *http.Request) {
	id := req.PathValue("id")
	h := r.lookup(id)
	if h == nil {
		cloudRefusal(w, 404, "unknown_home", "home "+id+" is not registered")
		return
	}
	if !isUpgrade(req) {
		cloudRefusal(w, 426, "upgrade_required", req.URL.Path+" is a WebSocket endpoint")
		return
	}
	conn, err := websocket.Accept(w, req, nil)
	if err != nil {
		return
	}
	conn.SetReadLimit(-1)
	ctx := req.Context()
	if _, ok := authenticate(ctx, conn, "attn-cloud/v1 auth home\n"+id+"\n", h.signPub, ed25519.SignatureSize); !ok {
		return
	}
	r.mu.Lock()
	if h.home != nil {
		closeWithoutWaiting(h.home, 4409, "replaced by a newer home connection")
	}
	h.home = conn
	conn.Write(ctx, websocket.MessageBinary, encodeEnvelope(frameReady, 0, nil))
	for connID, dev := range h.devices {
		conn.Write(ctx, websocket.MessageBinary, encodeEnvelope(frameOpen, connID, mustUnb64(dev.signPub)))
		dev.conn.Write(ctx, websocket.MessageBinary, encodeEnvelope(framePresence, connID, []byte{1}))
	}
	r.mu.Unlock()
	defer func() {
		r.mu.Lock()
		if h.home == conn {
			h.home = nil
			for connID, dev := range h.devices {
				dev.conn.Write(context.Background(), websocket.MessageBinary, encodeEnvelope(framePresence, connID, []byte{0}))
			}
		}
		r.mu.Unlock()
	}()
	for {
		kind, data, err := conn.Read(ctx)
		if err != nil {
			return
		}
		if kind == websocket.MessageText {
			respondToText(ctx, conn, data)
			continue
		}
		f, ok := readEnvelope(conn, data)
		if !ok {
			return
		}
		r.fromHome(ctx, h, f)
	}
}

// closeWithoutWaiting closes a socket whose peer may not read for a while, because Close waits for the peer's answer and the Cloud Relay's lock must not.
func closeWithoutWaiting(conn *websocket.Conn, code websocket.StatusCode, reason string) {
	go conn.Close(code, reason)
}

func respondToText(ctx context.Context, conn *websocket.Conn, data []byte) {
	if string(data) == "ping" {
		conn.Write(ctx, websocket.MessageText, []byte("pong"))
		return
	}
	writeCloudRelayError(ctx, conn, "text_frame", `text frames carry only "ping"; send binary frames`)
}

func readEnvelope(conn *websocket.Conn, data []byte) (envelope, bool) {
	if len(data) >= 1 && data[0] != 1 {
		conn.Close(4400, fmt.Sprintf("envelope version %d unsupported; relay speaks 1", data[0]))
		return envelope{}, false
	}
	f, err := decodeEnvelope(data)
	if err != nil {
		conn.Close(4400, "frame shorter than the 6-byte header")
		return envelope{}, false
	}
	return f, true
}

func writeCloudRelayError(ctx context.Context, conn *websocket.Conn, code, message string) {
	body, _ := json.Marshal(map[string]string{"code": code, "message": message})
	conn.Write(ctx, websocket.MessageBinary, encodeEnvelope(frameError, 0, body))
}

func mustUnb64(s string) []byte {
	out, _ := base64.RawURLEncoding.DecodeString(s)
	return out
}

func (r *fakeCloudRelay) fromHome(ctx context.Context, h *fakeHome, f envelope) {
	r.mu.Lock()
	defer r.mu.Unlock()
	switch f.kind {
	case frameData:
		if dev := h.devices[f.connID]; dev != nil {
			dev.conn.Write(ctx, websocket.MessageBinary, encodeEnvelope(frameData, f.connID, f.payload))
		} else {
			h.home.Write(ctx, websocket.MessageBinary, encodeEnvelope(frameClose, f.connID, nil))
		}
	case frameClose:
		if dev := h.devices[f.connID]; dev != nil {
			delete(h.devices, f.connID)
			closeWithoutWaiting(dev.conn, 4000, "closed by home")
		}
	case frameAllowlist:
		if r.holdLists {
			h.heldList = f.payload
			return
		}
		r.applyAllowlist(ctx, h, f.payload)
	case framePush:
		r.pushFromHome(ctx, h, f.payload)
	default:
		writeCloudRelayError(ctx, h.home, "unsupported_type", fmt.Sprintf("the relay takes no frame type %d from a home", f.kind))
	}
}

func (r *fakeCloudRelay) applyAllowlist(ctx context.Context, h *fakeHome, payload []byte) {
	var list struct {
		Devices  *[]string     `json:"devices"`
		Pairings []fakePairing `json:"pairings"`
	}
	if json.Unmarshal(payload, &list) != nil || list.Devices == nil {
		writeCloudRelayError(ctx, h.home, "bad_allowlist", "allowlist payload must be JSON: {devices, pairings}")
		return
	}
	if count := len(*list.Devices); count > maxAllowlist {
		writeCloudRelayError(ctx, h.home, "bad_allowlist", fmt.Sprintf("allowlist has %d devices; the limit is %d", count, maxAllowlist))
		return
	}
	for _, device := range *list.Devices {
		if _, ok := decodeKey(device); !ok {
			writeCloudRelayError(ctx, h.home, "bad_allowlist", fmt.Sprintf("%q is not a 32-byte key in base64url", device))
			return
		}
	}
	if count := len(list.Pairings); count > maxPairings {
		writeCloudRelayError(ctx, h.home, "bad_allowlist", fmt.Sprintf("allowlist has %d pairings; the limit is %d", count, maxPairings))
		return
	}
	for _, pairing := range list.Pairings {
		if pairing.TokenHash == nil || pairing.Until == nil {
			writeCloudRelayError(ctx, h.home, "bad_allowlist", "each pairing needs a token_hash and an until")
			return
		}
		if _, ok := decodeKey(*pairing.TokenHash); !ok {
			writeCloudRelayError(ctx, h.home, "bad_allowlist", fmt.Sprintf("token_hash %q is not 32 bytes in base64url", *pairing.TokenHash))
			return
		}
	}
	h.allowed, h.pairings = *list.Devices, list.Pairings
	for device := range h.tokens {
		if !slices.Contains(h.allowed, device) {
			delete(h.tokens, device)
		}
	}
	for conn, signPub := range h.challenged {
		if !h.admitsLocked(signPub) {
			delete(h.challenged, conn)
			closeWithoutWaiting(conn, 4403, notAdmittedReason)
		}
	}
	for connID, dev := range h.devices {
		if h.tokenRefusalLocked(dev.signPub, dev.tokenHash) != "" {
			delete(h.devices, connID)
			closeWithoutWaiting(dev.conn, 4403, notAdmittedReason)
			h.home.Write(ctx, websocket.MessageBinary, encodeEnvelope(frameClose, connID, nil))
		}
	}
	close(h.listApplied)
	h.listApplied = make(chan struct{})
	h.home.Write(ctx, websocket.MessageBinary, encodeEnvelope(frameAllowlist, 0, nil))
}

func (r *fakeCloudRelay) pushFromHome(ctx context.Context, h *fakeHome, payload []byte) {
	var push Push
	if json.Unmarshal(payload, &push) != nil {
		writeCloudRelayError(ctx, h.home, "bad_push", "push payload must be JSON: {device, ciphertext, collapse_id}")
		return
	}
	if _, err := base64.RawURLEncoding.DecodeString(push.Ciphertext); err != nil || push.Ciphertext == "" {
		writeCloudRelayError(ctx, h.home, "bad_push", "ciphertext must be non-empty base64url")
		return
	}
	if length := len(push.CollapseID); length < 1 || length > 64 {
		writeCloudRelayError(ctx, h.home, "bad_push", fmt.Sprintf("collapse_id must be 1 to 64 bytes; got %d", length))
		return
	}
	if !slices.Contains(h.allowed, push.Device) {
		writeCloudRelayError(ctx, h.home, "push_refused", "device "+push.Device+" is not on the home's allowlist")
		return
	}
	platform, ok := h.tokens[push.Device]
	if !ok {
		writeCloudRelayError(ctx, h.home, "push_no_token", "device "+push.Device+" has not registered a push token")
		return
	}
	maxCiphertextChars := 3985 // APNs 4,096 B cap minus 111 B alert JSON wrapper (docs/internal/cloud-relay-contract.md)
	if platform == "apns" && push.Silent {
		maxCiphertextChars = 4055 // APNs 4,096 B cap minus 41 B silent JSON wrapper
	} else if platform == "fcm" {
		maxCiphertextChars = 4092 // FCM 4,096 B data cap minus 4 B "attn" key
	}
	if len(push.Ciphertext) > maxCiphertextChars {
		writeCloudRelayError(ctx, h.home, "push_too_large", fmt.Sprintf("ciphertext is %d base64url chars; %s allows %d", len(push.Ciphertext), platform, maxCiphertextChars))
		return
	}
	r.pushes <- push
}

func (r *fakeCloudRelay) registerPushToken(w http.ResponseWriter, req *http.Request) {
	id := req.PathValue("id")
	if req.Method != http.MethodPost {
		cloudRefusal(w, 405, "method_not_allowed", "use POST /v1/homes/"+id+"/push-token")
		return
	}
	var body struct {
		DeviceSignPub string  `json:"device_sign_pub"`
		Platform      string  `json:"platform"`
		Environment   *string `json:"environment"`
		Token         string  `json:"token"`
		Sig           string  `json:"sig"`
	}
	if json.NewDecoder(req.Body).Decode(&body) != nil {
		cloudRefusal(w, 400, "bad_request", "body must be JSON: {device_sign_pub, platform, environment, token, sig}")
		return
	}
	pub, ok := decodeKey(body.DeviceSignPub)
	if !ok {
		cloudRefusal(w, 400, "bad_request", "device_sign_pub must be a 32-byte Ed25519 key, base64url")
		return
	}
	service, refusal := pushService(body.Platform, body.Environment, body.Token)
	if refusal != "" {
		cloudRefusal(w, 400, "bad_request", refusal)
		return
	}
	sig, err := base64.RawURLEncoding.DecodeString(body.Sig)
	message := "attn-cloud/v1 push-token\n" + id + "\n" + body.DeviceSignPub + "\n" + service + "\n" + body.Token
	if err != nil || !ed25519.Verify(pub, []byte(message), sig) {
		cloudRefusal(w, 401, "bad_signature", "sig does not verify against device_sign_pub")
		return
	}
	h := r.lookup(id)
	if h == nil {
		cloudRefusal(w, 404, "unknown_home", "home "+id+" is not registered")
		return
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	if !slices.Contains(h.allowed, body.DeviceSignPub) {
		cloudRefusal(w, 403, "device_not_allowed", "device "+body.DeviceSignPub+" is not on the home's allowlist")
		return
	}
	h.tokens[body.DeviceSignPub] = body.Platform
	w.Header().Set("content-type", "application/json")
	w.Write([]byte("{}"))
}

func pushService(platform string, environment *string, token string) (string, string) {
	switch platform {
	case "apns":
		if environment == nil || (*environment != "sandbox" && *environment != "production") {
			return "", "environment must be sandbox or production"
		}
		bytes, err := hex.DecodeString(token)
		if err != nil || token != strings.ToLower(token) {
			return "", "token must be lowercase hex with an even number of digits"
		}
		if len(bytes) < 16 || len(bytes) > 200 {
			return "", fmt.Sprintf("token must be 16 to 200 bytes; got %d", len(bytes))
		}
		return *environment, ""
	case "fcm":
		if environment != nil {
			return "", "an fcm token has no environment"
		}
		if len(token) < 32 || len(token) > 4096 || !fcmTokenPattern.MatchString(token) {
			return "", "token must be 32 to 4096 characters of A-Z a-z 0-9 - _ :"
		}
		return "fcm", ""
	default:
		return "", fmt.Sprintf("platform must be \"apns\" or \"fcm\"; got %q", platform)
	}
}

var fcmTokenPattern = regexp.MustCompile(`^[A-Za-z0-9_:-]+$`)

// awaitAllowed returns once the home's allowlist holds the device, which is when a real phone's retried token registration succeeds.
func (r *fakeCloudRelay) awaitAllowed(ctx context.Context, homeID, signPub string) error {
	h := r.lookup(homeID)
	for {
		r.mu.Lock()
		allowed, applied := slices.Contains(h.allowed, signPub), h.listApplied
		r.mu.Unlock()
		if allowed {
			return nil
		}
		select {
		case <-applied:
		case <-ctx.Done():
			return fmt.Errorf("the home's allowlist never named device %s: %w", signPub, ctx.Err())
		}
	}
}

func (h *fakeHome) admitsLocked(signPub string) bool {
	return slices.Contains(h.allowed, signPub) || len(h.livePairingsLocked()) > 0
}

func (h *fakeHome) livePairingsLocked() []string {
	var hashes []string
	for _, pairing := range h.pairings {
		if time.Now().UnixMilli() < *pairing.Until {
			hashes = append(hashes, *pairing.TokenHash)
		}
	}
	return hashes
}

// tokenRefusalLocked says why an authenticated device can't be live, or returns "" when it can.
func (h *fakeHome) tokenRefusalLocked(signPub, tokenHash string) string {
	if slices.Contains(h.allowed, signPub) {
		return ""
	}
	live := h.livePairingsLocked()
	if len(live) == 0 {
		return notAdmittedReason
	}
	if tokenHash == "" {
		return noTokenReason
	}
	if !slices.Contains(live, tokenHash) {
		return wrongTokenReason
	}
	return ""
}

func (r *fakeCloudRelay) serveDevice(w http.ResponseWriter, req *http.Request) {
	id := req.PathValue("id")
	h := r.lookup(id)
	if h == nil {
		cloudRefusal(w, 404, "unknown_home", "home "+id+" is not registered")
		return
	}
	if !isUpgrade(req) {
		cloudRefusal(w, 426, "upgrade_required", req.URL.Path+" is a WebSocket endpoint")
		return
	}
	signPub := req.URL.Query().Get("device_sign_pub")
	if _, ok := decodeKey(signPub); !ok {
		cloudRefusal(w, 400, "bad_request", "device_sign_pub must be a 32-byte Ed25519 key, base64url")
		return
	}
	conn, err := websocket.Accept(w, req, nil)
	if err != nil {
		return
	}
	conn.SetReadLimit(-1)
	r.mu.Lock()
	admitted := h.admitsLocked(signPub)
	if admitted {
		h.challenged[conn] = signPub
	}
	r.mu.Unlock()
	if !admitted {
		conn.Close(4403, notAdmittedReason)
		return
	}
	ctx := req.Context()
	auth, ok := authenticate(ctx, conn, "attn-cloud/v1 auth device\n"+id+"\n", mustUnb64(signPub), ed25519.SignatureSize, ed25519.SignatureSize+sha256.Size)
	if !ok {
		r.mu.Lock()
		delete(h.challenged, conn)
		r.mu.Unlock()
		return
	}
	r.mu.Lock()
	delete(h.challenged, conn)
	tokenHash := ""
	if len(auth) > ed25519.SignatureSize {
		hash := sha256.Sum256(auth[ed25519.SignatureSize:])
		tokenHash = b64(hash[:])
	}
	if refusal := h.tokenRefusalLocked(signPub, tokenHash); refusal != "" {
		r.mu.Unlock()
		conn.Close(4403, refusal)
		return
	}
	h.nextConn++
	connID := h.nextConn
	h.devices[connID] = &fakeDevice{conn: conn, signPub: signPub, tokenHash: tokenHash}
	online := byte(0)
	conn.Write(ctx, websocket.MessageBinary, encodeEnvelope(frameReady, connID, nil))
	if h.home != nil {
		online = 1
		h.home.Write(ctx, websocket.MessageBinary, encodeEnvelope(frameOpen, connID, mustUnb64(signPub)))
	}
	conn.Write(ctx, websocket.MessageBinary, encodeEnvelope(framePresence, connID, []byte{online}))
	r.mu.Unlock()
	defer func() {
		r.mu.Lock()
		if h.devices[connID] != nil {
			delete(h.devices, connID)
			if h.home != nil {
				h.home.Write(context.Background(), websocket.MessageBinary, encodeEnvelope(frameClose, connID, nil))
			}
		}
		r.mu.Unlock()
	}()
	for {
		kind, data, err := conn.Read(ctx)
		if err != nil {
			return
		}
		if kind == websocket.MessageText {
			respondToText(ctx, conn, data)
			continue
		}
		f, ok := readEnvelope(conn, data)
		if !ok {
			return
		}
		if f.kind != frameData {
			writeCloudRelayError(ctx, conn, "unsupported_type", fmt.Sprintf("devices send only data frames; got type %d", f.kind))
			continue
		}
		if f.connID != connID {
			conn.Close(4400, fmt.Sprintf("conn_id %d is not this socket's %d", f.connID, connID))
			return
		}
		r.mu.Lock()
		if h.home != nil {
			h.home.Write(ctx, websocket.MessageBinary, data)
		} else {
			conn.Write(ctx, websocket.MessageBinary, encodeEnvelope(framePresence, connID, []byte{0}))
		}
		r.mu.Unlock()
	}
}
