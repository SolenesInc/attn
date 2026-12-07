package cloudlink

import (
	"bytes"
	"context"
	"crypto/hkdf"
	"crypto/rand"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"net/http"
	"slices"
	"sync"
	"time"

	"nhooyr.io/websocket"
)

const (
	PairingLifetime = 10 * time.Minute
	// pingEvery stays under the contract's 20 s; a ping still unanswered at the next tick means the path is gone.
	// The deployed Cloud Relay echoed at p99 44.7 ms (s-9ywtg5).
	pingEvery = 15 * time.Second
	// connectWithin bounds dial, challenge and ready; the Cloud Relay round trip measured 42 ms at p50.
	connectWithin = 15 * time.Second
	// A reconnect through the same Cloud Relay took about 100 ms (s-9ywtg5), so the first retry waits that long.
	firstRetry = 100 * time.Millisecond
	lastRetry  = 10 * time.Second
)

const closeReplaced websocket.StatusCode = 4409

type Pairing struct {
	PhoneID       string
	ProfileID     string
	PhoneSignPub  []byte
	PhoneNoisePub []byte
	Name          string
	PushKey       *PushKey
	// API is the Home Gateway api the phone spoke at its last hello; 0 before it first connects.
	API int
}

type Phone struct {
	ID        string
	ProfileID string
}

type Stream interface {
	Recv() ([]byte, error)
	Send([]byte) error
	Close() error
}

type Home interface {
	Pairings() ([]Pairing, error)
	AddPairing(Pairing) error
	// PushKey returns the pairing's push key, storing fresh first when the pairing has none.
	PushKey(phone Phone, fresh PushKey) (PushKey, error)
	// Serve answers the phone over stream. pushKey is the pairing's, for the phone to open its notes with.
	Serve(phone Phone, stream Stream, pushKey PushKey)
	Changed()
	Logf(format string, args ...any)
}

type Config struct {
	CloudURL        string
	HomeName        string
	Identity        Identity
	Home            Home
	HTTP            *http.Client
	PairingLifetime time.Duration
}

type State string

const (
	StateConnecting State = "connecting"
	StateConnected  State = "connected"
)

type Status struct {
	State  State
	Error  string
	HomeID string
}

type PairingCode struct {
	ProfileID   string
	PairingID   string
	ExpiresAt   time.Time
	QR          string
	OldPhoneApp bool
	secret      []byte
	holder      any
}

const relayTokenLabel = "attn-cloud/v1 relay token"

func relayToken(secret []byte) []byte {
	token, _ := hkdf.Key(sha256.New, secret, nil, relayTokenLabel, sha256.Size)
	return token
}

type QR struct {
	V            int    `json:"v"`
	Cloud        string `json:"cloud"`
	HomeID       string `json:"home_id"`
	HomeName     string `json:"home_name"`
	HomeNoisePub string `json:"home_noise_pub"`
	ProfileID    string `json:"profile_id"`
	ProfileName  string `json:"profile_name"`
	PairingID    string `json:"pairing_id"`
	Secret       string `json:"secret"`
}

type Link struct {
	cfg Config
	now func() time.Time

	mu           sync.Mutex
	status       Status
	pairingCodes map[string]*PairingCode
	oldPhoneApps map[Phone]bool
	session      *session
	nextConnect  chan struct{}
}

func New(cfg Config) *Link {
	if cfg.HTTP == nil {
		transport := http.DefaultTransport.(*http.Transport).Clone()
		transport.DisableKeepAlives = true
		cfg.HTTP = &http.Client{Transport: transport}
	}
	if cfg.PairingLifetime == 0 {
		cfg.PairingLifetime = PairingLifetime
	}
	return &Link{cfg: cfg, now: time.Now, pairingCodes: map[string]*PairingCode{}, oldPhoneApps: map[Phone]bool{}, nextConnect: make(chan struct{}), status: Status{State: StateConnecting, HomeID: cfg.Identity.HomeID()}}
}

func (l *Link) Status() Status {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.status
}

// NextConnect closes on the link's next connect. Take it before a Push, so a connect between the two is not missed.
func (l *Link) NextConnect() <-chan struct{} {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.nextConnect
}

func (l *Link) announceConnect() {
	l.mu.Lock()
	defer l.mu.Unlock()
	close(l.nextConnect)
	l.nextConnect = make(chan struct{})
}

func (l *Link) setStatus(state State, err error) {
	l.mu.Lock()
	l.status.State = state
	l.status.Error = ""
	if err != nil {
		l.status.Error = err.Error()
	}
	l.status.HomeID = l.cfg.Identity.HomeID()
	l.mu.Unlock()
	l.cfg.Home.Changed()
}

func (l *Link) PairingCodes() []PairingCode {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.pairingCodesLocked()
}

func (l *Link) pairingCodesLocked() []PairingCode {
	l.dropExpiredLocked()
	out := make([]PairingCode, 0, len(l.pairingCodes))
	for _, pairingCode := range l.pairingCodes {
		out = append(out, *pairingCode)
	}
	slices.SortFunc(out, func(a, b PairingCode) int { return a.ExpiresAt.Compare(b.ExpiresAt) })
	return out
}

func (l *Link) dropExpiredLocked() {
	now := l.now()
	for profile, pairingCode := range l.pairingCodes {
		if !now.Before(pairingCode.ExpiresAt) {
			delete(l.pairingCodes, profile)
		}
	}
}

func (l *Link) NewPairingCode(profileID, profileName string, holder any) (PairingCode, error) {
	homeID := l.cfg.Identity.HomeID()
	if homeID == "" {
		status := l.Status()
		return PairingCode{}, fmt.Errorf("this home has not registered with Attn Cloud yet (%s); a QR code needs its home id", orWaiting(status.Error))
	}
	secret := randomBytes(32)
	pairingCode := &PairingCode{ProfileID: profileID, PairingID: b64(randomBytes(9)), ExpiresAt: l.now().Add(l.cfg.PairingLifetime), secret: secret, holder: holder}
	qr, _ := json.Marshal(QR{
		V: 1, Cloud: l.cfg.CloudURL, HomeID: homeID, HomeName: l.cfg.HomeName,
		HomeNoisePub: b64(l.cfg.Identity.NoiseKey.Public), ProfileID: profileID, ProfileName: profileName,
		PairingID: pairingCode.PairingID, Secret: b64(secret),
	})
	pairingCode.QR = string(qr)
	l.mu.Lock()
	l.pairingCodes[profileID] = pairingCode
	s := l.session
	l.mu.Unlock()
	time.AfterFunc(l.cfg.PairingLifetime, l.sendAllowlist)
	l.cfg.Home.Changed()
	if s != nil {
		if err := s.allowlistApplied(); err != nil {
			l.mu.Lock()
			if l.pairingCodes[profileID] == pairingCode {
				delete(l.pairingCodes, profileID)
			}
			l.mu.Unlock()
			l.cfg.Home.Changed()
			return PairingCode{}, fmt.Errorf("the Cloud Relay did not open the pairing window: %w", err)
		}
	}
	return *pairingCode, nil
}

// OldPhoneApps names the pairings whose phone last tried a handshake from an attn app too old for the post-quantum handshake.
func (l *Link) OldPhoneApps() map[Phone]bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	return maps.Clone(l.oldPhoneApps)
}

func (l *Link) refusedOldPhoneApp(phone Phone) {
	l.mu.Lock()
	l.oldPhoneApps[phone] = true
	l.mu.Unlock()
	l.cfg.Home.Changed()
}

func (l *Link) refusedOldPhoneAppOnPairingCode(pairingID string) error {
	l.mu.Lock()
	l.dropExpiredLocked()
	var pairingCode *PairingCode
	for _, live := range l.pairingCodes {
		if live.PairingID == pairingID {
			pairingCode = live
		}
	}
	if pairingCode != nil {
		pairingCode.OldPhoneApp = true
	}
	l.mu.Unlock()
	if pairingCode == nil {
		return fmt.Errorf("pairing code %s was already used or expired", pairingID)
	}
	l.cfg.Home.Changed()
	return nil
}

func (l *Link) answeredPhoneApp(phone Phone) {
	l.mu.Lock()
	wasOld := l.oldPhoneApps[phone]
	delete(l.oldPhoneApps, phone)
	l.mu.Unlock()
	if wasOld {
		l.cfg.Home.Changed()
	}
}

func (l *Link) CancelPairingCode(profileID string) {
	if l.dropPairingCode(profileID) {
		l.cfg.Home.Changed()
		l.sendAllowlist()
	}
}

func (l *Link) CancelPairingCodesHeldBy(holder any) {
	l.mu.Lock()
	ended := false
	for profile, pairingCode := range l.pairingCodes {
		if pairingCode.holder == holder {
			delete(l.pairingCodes, profile)
			ended = true
		}
	}
	l.mu.Unlock()
	if ended {
		l.cfg.Home.Changed()
		l.sendAllowlist()
	}
}

func (l *Link) dropPairingCode(profileID string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	_, held := l.pairingCodes[profileID]
	delete(l.pairingCodes, profileID)
	return held
}

func orWaiting(err string) string {
	if err == "" {
		return "still connecting"
	}
	return err
}

func randomBytes(n int) []byte {
	out := make([]byte, n)
	_, _ = rand.Read(out)
	return out
}

func (l *Link) secretFor(claim firstMessage) ([]byte, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.dropExpiredLocked()
	for _, pairingCode := range l.pairingCodes {
		if pairingCode.PairingID == claim.PairingID {
			return pairingCode.secret, nil
		}
	}
	return nil, fmt.Errorf("pairing code %s was already used or expired after %s; show a new one", claim.PairingID, l.cfg.PairingLifetime)
}

func (l *Link) spendPairingCodeIntoPairing(pairingID string, pairingFor func(profileID string) Pairing) (Pairing, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.dropExpiredLocked()
	for profile, pairingCode := range l.pairingCodes {
		if pairingCode.PairingID == pairingID {
			pairing := pairingFor(profile)
			if err := l.cfg.Home.AddPairing(pairing); err != nil {
				return Pairing{}, err
			}
			delete(l.pairingCodes, profile)
			return pairing, nil
		}
	}
	return Pairing{}, fmt.Errorf("pairing code %s was used by another phone first or expired; show a new one", pairingID)
}

func (l *Link) Connected() map[Phone]bool {
	l.mu.Lock()
	s := l.session
	l.mu.Unlock()
	connected := map[Phone]bool{}
	if s == nil {
		return connected
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	for _, dev := range s.phones {
		if dev.stream != nil {
			connected[dev.phone] = true
		}
	}
	return connected
}

func (l *Link) Revoked(phone Phone) {
	l.closeWhere(func(d Phone) bool { return d == phone })
}

func (l *Link) ProfileRemoved(profileID string) {
	l.dropPairingCode(profileID)
	l.closeWhere(func(d Phone) bool { return d.ProfileID == profileID })
}

func (l *Link) closeWhere(match func(Phone) bool) {
	l.sendAllowlist()
	l.mu.Lock()
	s := l.session
	l.mu.Unlock()
	if s != nil {
		s.closePhones(match)
	}
}

func (l *Link) sendAllowlist() {
	l.mu.Lock()
	s := l.session
	l.mu.Unlock()
	if s == nil {
		return
	}
	if err := s.sendAllowlist(); err != nil {
		l.cfg.Home.Logf("cloudlink: sending the allowlist: %v", err)
	}
}

func (l *Link) allowlist() (allowlist, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	pairings, err := l.cfg.Home.Pairings()
	if err != nil {
		return allowlist{}, err
	}
	list := allowlist{Phones: []string{}, Pairings: []pairingWindow{}}
	for _, pairing := range pairings {
		key := b64(pairing.PhoneSignPub)
		if !slices.Contains(list.Phones, key) {
			list.Phones = append(list.Phones, key)
		}
	}
	for _, pairingCode := range l.pairingCodesLocked() {
		hash := sha256.Sum256(relayToken(pairingCode.secret))
		list.Pairings = append(list.Pairings, pairingWindow{TokenHash: b64(hash[:]), Until: pairingCode.ExpiresAt.UnixMilli()})
	}
	return list, nil
}

func (l *Link) Run(ctx context.Context) {
	wait := firstRetry
	for {
		connected, err := l.connect(ctx)
		if ctx.Err() != nil {
			return
		}
		if connected >= lastRetry {
			wait = firstRetry
		}
		l.cfg.Home.Logf("cloudlink: lost the Cloud Relay (%v); reconnecting in %s", err, wait)
		l.setStatus(StateConnecting, err)
		select {
		case <-time.After(wait):
		case <-ctx.Done():
			return
		}
		wait = min(wait*2, lastRetry)
	}
}

func (l *Link) homeID(ctx context.Context, forceRegister bool) (string, error) {
	if id := l.cfg.Identity.HomeID(); id != "" && !forceRegister {
		return id, nil
	}
	id, err := register(ctx, l.cfg.HTTP, l.cfg.CloudURL, l.cfg.Identity, l.cfg.HomeName)
	if err != nil {
		return "", err
	}
	if err := l.cfg.Identity.saveHomeID(id); err != nil {
		return "", err
	}
	return id, nil
}

func (l *Link) dial(ctx context.Context) (*websocket.Conn, bool, error) {
	ctx, cancel := context.WithTimeout(ctx, connectWithin)
	defer cancel()
	homeID, err := l.homeID(ctx, false)
	if err != nil {
		return nil, false, err
	}
	conn, err := dialHome(ctx, l.cfg.HTTP, l.cfg.CloudURL, l.cfg.Identity, homeID)
	if errors.Is(err, errUnknownHome) {
		if homeID, err = l.homeID(ctx, true); err != nil {
			return nil, false, err
		}
		conn, err = dialHome(ctx, l.cfg.HTTP, l.cfg.CloudURL, l.cfg.Identity, homeID)
	}
	if errors.Is(err, context.DeadlineExceeded) {
		return nil, false, fmt.Errorf("the Cloud Relay at %s did not answer within %s", l.cfg.CloudURL, connectWithin)
	}
	if err != nil {
		return nil, false, err
	}
	ver, verErr := fetchVersion(ctx, l.cfg.HTTP, l.cfg.CloudURL)
	if verErr != nil {
		l.cfg.Home.Logf("cloudlink: reading Cloud Relay version (silent pushes disabled): %v", verErr)
	}
	return conn, verErr == nil && ver.PushSilent, nil
}

func (l *Link) connect(ctx context.Context) (time.Duration, error) {
	conn, pushSilent, err := l.dial(ctx)
	if err != nil {
		return 0, err
	}
	began := time.Now()
	ctx, cancel := context.WithCancelCause(ctx)
	s := &session{link: l, conn: conn, pushSilent: pushSilent, ctx: ctx, lost: cancel, phones: map[uint32]*phoneConn{}, allowChanged: make(chan struct{})}
	defer func() {
		cancel(nil)
		conn.CloseNow()
		l.mu.Lock()
		if l.session == s {
			l.session = nil
		}
		l.mu.Unlock()
		s.closeAll()
	}()
	l.mu.Lock()
	l.session = s
	l.mu.Unlock()
	if err := s.sendAllowlist(); err != nil {
		return time.Since(began), err
	}
	l.setStatus(StateConnected, nil)
	l.announceConnect()
	go s.heartbeat()
	err = s.read()
	return time.Since(began), err
}

type session struct {
	link       *Link
	conn       *websocket.Conn
	pushSilent bool
	ctx        context.Context
	lost       context.CancelCauseFunc

	pongMu     sync.Mutex
	pingUnseen bool

	mu      sync.Mutex
	phones  map[uint32]*phoneConn
	serving sync.WaitGroup

	allow         sync.Mutex
	allowSent     uint64
	allowAnswered uint64
	allowRefusal  error
	allowChanged  chan struct{}
}

func (s *session) write(kind frameType, connID uint32, payload []byte) error {
	return s.conn.Write(s.ctx, websocket.MessageBinary, encodeFrame(kind, connID, payload))
}

func (s *session) sendAllowlist() error {
	_, err := s.sendAllowlistNumbered()
	return err
}

func (s *session) sendAllowlistNumbered() (uint64, error) {
	s.allow.Lock()
	defer s.allow.Unlock()
	list, err := s.link.allowlist()
	if err != nil {
		return 0, err
	}
	payload, _ := json.Marshal(list)
	if err := s.write(frameAllowlist, 0, payload); err != nil {
		return 0, err
	}
	s.allowSent++
	return s.allowSent, nil
}

func (s *session) allowlistApplied() error {
	seq, err := s.sendAllowlistNumbered()
	if err != nil {
		return err
	}
	timeout := time.NewTimer(connectWithin)
	defer timeout.Stop()
	for {
		s.allow.Lock()
		answered, refusal, changed := s.allowAnswered, s.allowRefusal, s.allowChanged
		s.allow.Unlock()
		if answered >= seq {
			return refusal
		}
		select {
		case <-changed:
		case <-s.ctx.Done():
			return fmt.Errorf("lost the Cloud Relay before it answered: %w", context.Cause(s.ctx))
		case <-timeout.C:
			return fmt.Errorf("no answer within %s", connectWithin)
		}
	}
}

func (s *session) allowlistAnswered(refusal error) {
	s.allow.Lock()
	s.allowAnswered++
	s.allowRefusal = refusal
	close(s.allowChanged)
	s.allowChanged = make(chan struct{})
	s.allow.Unlock()
}

func (s *session) heartbeat() {
	ticker := time.NewTicker(pingEvery)
	defer ticker.Stop()
	for {
		select {
		case <-s.ctx.Done():
			return
		case <-ticker.C:
		}
		s.pongMu.Lock()
		unanswered := s.pingUnseen
		s.pingUnseen = true
		s.pongMu.Unlock()
		if unanswered {
			s.lost(fmt.Errorf("the Cloud Relay did not answer a ping within %s", pingEvery))
			return
		}
		if err := s.conn.Write(s.ctx, websocket.MessageText, []byte("ping")); err != nil {
			s.lost(err)
			return
		}
	}
}

func (s *session) read() error {
	for {
		kind, data, err := s.conn.Read(s.ctx)
		if err != nil {
			if cause := context.Cause(s.ctx); cause != nil && !errors.Is(cause, context.Canceled) {
				return cause
			}
			if websocket.CloseStatus(err) == closeReplaced {
				return errors.New("another attn daemon with this home's identity connected to the Cloud Relay; two daemons share one data directory's cloud keys")
			}
			return err
		}
		if kind == websocket.MessageText {
			if string(data) == "pong" {
				s.pongMu.Lock()
				s.pingUnseen = false
				s.pongMu.Unlock()
			}
			continue
		}
		f, err := decodeFrame(data)
		if err != nil {
			return err
		}
		s.handle(f)
	}
}

func (s *session) handle(f frame) {
	logf := s.link.cfg.Home.Logf
	switch f.kind {
	case frameOpen:
		s.mu.Lock()
		s.phones[f.connID] = &phoneConn{session: s, connID: f.connID, signPub: bytes.Clone(f.payload), openedAt: time.Now()}
		s.mu.Unlock()
	case frameData:
		s.mu.Lock()
		dev := s.phones[f.connID]
		s.mu.Unlock()
		if dev == nil {
			return
		}
		if err := dev.receive(f.payload); err != nil {
			logf("cloudlink: phone connection %d: %v", f.connID, err)
			dev.close()
		}
	case frameClose:
		s.mu.Lock()
		dev := s.phones[f.connID]
		s.mu.Unlock()
		if dev != nil {
			dev.end()
		}
	case frameAllowlist:
		s.allowlistAnswered(nil)
	case frameError:
		logf("cloudlink: the Cloud Relay reported %s", f.payload)
		var reported struct {
			Code    string `json:"code"`
			Message string `json:"message"`
		}
		if json.Unmarshal(f.payload, &reported) == nil && reported.Code == "bad_allowlist" {
			s.allowlistAnswered(errors.New(reported.Message))
		}
	case framePresence:
	default:
		logf("cloudlink: the Cloud Relay sent frame type %d, which this home does not know", f.kind)
	}
}

func (s *session) closePhones(match func(Phone) bool) {
	s.mu.Lock()
	var matches []*phoneConn
	for _, dev := range s.phones {
		if dev.stream != nil && match(dev.phone) {
			matches = append(matches, dev)
		}
	}
	s.mu.Unlock()
	for _, dev := range matches {
		dev.close()
	}
}

func (s *session) closeAll() {
	s.mu.Lock()
	phones := make([]*phoneConn, 0, len(s.phones))
	for _, dev := range s.phones {
		phones = append(phones, dev)
	}
	s.mu.Unlock()
	for _, dev := range phones {
		dev.end()
	}
	s.serving.Wait()
}

type phoneConn struct {
	session  *session
	connID   uint32
	signPub  []byte
	openedAt time.Time

	kind       handshakeKind
	msg1At     time.Time
	answeredAt time.Time
	answered   *answered
	phone      Phone
	pairing    *Pairing
	stream     *stream
}

func (d *phoneConn) receive(payload []byte) error {
	switch {
	case d.answered == nil:
		return d.answer(payload)
	case d.stream == nil:
		return d.acceptFirstMessage(payload)
	default:
		plaintext, err := d.answered.transport.open(payload)
		if err != nil {
			return fmt.Errorf("decrypting: %w", err)
		}
		d.stream.deliver(plaintext)
		return nil
	}
}

func (d *phoneConn) answer(payload []byte) error {
	if len(payload) < 1 {
		return errors.New("an empty first message")
	}
	d.kind, d.msg1At = handshakeKind(payload[0]), time.Now()
	link := d.session.link
	switch d.kind {
	case handshakeClassicalPaired, handshakeClassicalPair:
		d.leaveOldPhoneAppUnanswered(payload[1:])
		return nil
	case handshakePaired, handshakePair:
	default:
		return fmt.Errorf("handshake kind %d is not one this home knows (3 paired, 4 pair)", d.kind)
	}
	result, err := answer(d.kind, link.cfg.Identity.NoiseKey, d.signPub, payload[1:], nil, encapsulate, d.admit(d.kind))
	if err != nil {
		_ = d.session.write(frameData, d.connID, nil)
		return err
	}
	d.answered, d.answeredAt = &result, time.Now()
	return d.session.write(frameData, d.connID, result.reply)
}

func (d *phoneConn) leaveOldPhoneAppUnanswered(msg1 []byte) {
	unmarked := ""
	if err := d.markOldPhoneApp(msg1); err != nil {
		unmarked = "; marked nothing: " + err.Error()
	}
	d.session.link.cfg.Home.Logf("cloudlink: phone connection %d: left phone %s's classical handshake (kind %d) unanswered: its attn app predates the post-quantum handshake; update the attn app on that phone%s",
		d.connID, KeyID(d.signPub), d.kind, unmarked)
}

func (d *phoneConn) markOldPhoneApp(msg1 []byte) error {
	link := d.session.link
	hs, claim, err := readClaim(d.kind, link.cfg.Identity.NoiseKey, d.signPub, msg1, nil)
	if err != nil {
		return err
	}
	if d.kind == handshakeClassicalPair {
		return link.refusedOldPhoneAppOnPairingCode(claim.PairingID)
	}
	pairing, err := link.pairingOf(KeyID(d.signPub), claim, hs.PeerStatic())
	if err != nil {
		return err
	}
	link.refusedOldPhoneApp(Phone{ID: pairing.PhoneID, ProfileID: pairing.ProfileID})
	return nil
}

func (d *phoneConn) logHandshake() {
	d.session.link.cfg.Home.Logf("cloudlink: phone %s connected with handshake kind %d; msg1 came %s after the Cloud Relay's open, the first message %s after the home's reply",
		KeyID(d.signPub), d.kind, d.msg1At.Sub(d.openedAt).Round(time.Millisecond), time.Since(d.answeredAt).Round(time.Millisecond))
}

func (d *phoneConn) admit(kind handshakeKind) admitter {
	link := d.session.link
	return func(claim firstMessage, phoneNoisePub []byte) ([]byte, error) {
		if kind == handshakePair {
			return link.secretFor(claim)
		}
		pairing, err := link.pairingOf(KeyID(d.signPub), claim, phoneNoisePub)
		if err != nil {
			return nil, err
		}
		d.pairing = &pairing
		return nil, nil
	}
}

func (l *Link) pairingOf(phoneID string, claim firstMessage, phoneNoisePub []byte) (Pairing, error) {
	pairing, err := l.findPairing(phoneID, claim.ProfileID)
	if err != nil {
		return Pairing{}, err
	}
	if !bytes.Equal(phoneNoisePub, pairing.PhoneNoisePub) {
		return Pairing{}, errors.New("a paired phone presented a Noise key other than the one it paired with")
	}
	return pairing, nil
}

func (l *Link) findPairing(phoneID, profileID string) (Pairing, error) {
	pairings, err := l.cfg.Home.Pairings()
	if err != nil {
		return Pairing{}, err
	}
	for _, pairing := range pairings {
		if pairing.PhoneID == phoneID && pairing.ProfileID == profileID {
			return pairing, nil
		}
	}
	return Pairing{}, fmt.Errorf("phone %s has no pairing with profile %q on this home; it was revoked or never paired", phoneID, profileID)
}

// The first transport message is the first proof that a pairing phone holds the secret.
func (d *phoneConn) acceptFirstMessage(ciphertext []byte) error {
	plaintext, err := d.answered.transport.open(ciphertext)
	if err != nil {
		return fmt.Errorf("decrypting the first message after the handshake: %w", err)
	}
	d.logHandshake()
	link := d.session.link
	if d.answered.pairing {
		claim := d.answered.claim
		pairing, err := link.spendPairingCodeIntoPairing(claim.PairingID, func(profileID string) Pairing {
			return Pairing{PhoneID: KeyID(d.signPub), ProfileID: profileID, PhoneSignPub: d.signPub, PhoneNoisePub: d.answered.peerStatic, Name: claim.PhoneName}
		})
		if err != nil {
			return err
		}
		d.pairing = &pairing
		link.sendAllowlist()
		link.cfg.Home.Changed()
	}
	if err := d.openStreamIfStillPaired(plaintext); err != nil {
		return err
	}
	link.answeredPhoneApp(d.phone)
	pushKey, err := link.cfg.Home.PushKey(d.phone, NewPushKey())
	if err != nil {
		return fmt.Errorf("the pairing's push key: %w", err)
	}
	d.session.serving.Add(1)
	go func() {
		defer d.session.serving.Done()
		link.cfg.Home.Serve(d.phone, d.stream, pushKey)
	}()
	return nil
}

func (d *phoneConn) openStreamIfStillPaired(first []byte) error {
	s := d.session
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.phones[d.connID] != d {
		return errors.New("the phone's connection closed during its handshake")
	}
	if _, err := s.link.findPairing(d.pairing.PhoneID, d.pairing.ProfileID); err != nil {
		return err
	}
	d.phone = Phone{ID: d.pairing.PhoneID, ProfileID: d.pairing.ProfileID}
	d.stream = &stream{dev: d, in: make(chan []byte, 1), done: make(chan struct{})}
	d.stream.in <- first
	return nil
}

func (d *phoneConn) close() {
	if d.forget() {
		_ = d.session.write(frameClose, d.connID, nil)
	}
	d.endStream()
}

func (d *phoneConn) end() {
	d.forget()
	d.endStream()
}

func (d *phoneConn) forget() bool {
	d.session.mu.Lock()
	defer d.session.mu.Unlock()
	if d.session.phones[d.connID] != d {
		return false
	}
	delete(d.session.phones, d.connID)
	return true
}

func (d *phoneConn) endStream() {
	if d.stream != nil {
		d.stream.end()
	}
}

type stream struct {
	dev    *phoneConn
	sendMu sync.Mutex
	in     chan []byte
	done   chan struct{}
	once   sync.Once
}

func (st *stream) deliver(message []byte) {
	select {
	case st.in <- message:
	case <-st.done:
	}
}

func (st *stream) Recv() ([]byte, error) {
	select {
	case message := <-st.in:
		return message, nil
	case <-st.done:
		return nil, io.EOF
	}
}

func (st *stream) Send(message []byte) error {
	st.sendMu.Lock()
	defer st.sendMu.Unlock()
	select {
	case <-st.done:
		return io.ErrClosedPipe
	default:
	}
	sealed, err := st.dev.answered.transport.seal(message)
	if err != nil {
		return err
	}
	return st.dev.session.write(frameData, st.dev.connID, sealed)
}

func (st *stream) Close() error {
	st.dev.close()
	return nil
}

func (st *stream) end() {
	st.once.Do(func() { close(st.done) })
}
