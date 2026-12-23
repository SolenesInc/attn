package daemon

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const defaultCloudURL = "https://cloud.attn.codes"

func cloudURL() string {
	if url := strings.TrimSpace(os.Getenv(config.CloudURLEnv)); url != "" {
		return strings.TrimRight(url, "/")
	}
	return defaultCloudURL
}

func pairingLifetime() time.Duration {
	lifetime, err := time.ParseDuration(os.Getenv(config.PairingLifetimeEnv))
	if err != nil || lifetime <= 0 {
		return cloudlink.PairingLifetime
	}
	return lifetime
}

type phonesRuntime struct {
	configuring sync.Mutex
	mu          sync.Mutex
	link        *cloudlink.Link
	stop        context.CancelFunc
	done        chan struct{}
	pushes      *phonePushes
	whyUnlinked string
}

const outpostUnlinked = "this daemon is an outpost; phones reach its agents through its home, so turn on phone access there"

func (d *Daemon) configurePhoneAccess() {
	d.home.phones.configuring.Lock()
	defer d.home.phones.configuring.Unlock()
	switch {
	case !d.phoneAccessEnabled():
		d.stopCloudLink("")
		d.forgetHeldPhonePushes()
	case !d.enrollmentStatus().IsHome():
		d.stopCloudLink(outpostUnlinked)
	case d.home.IdleReason() != "":
		d.stopCloudLink(d.home.IdleReason())
	default:
		d.startCloudLink()
	}
	d.publishFact(FactPhonesChanged, "", nil)
}

func (d *Daemon) startCloudLink() {
	d.home.phones.mu.Lock()
	defer d.home.phones.mu.Unlock()
	if d.home.phones.link != nil {
		return
	}
	identity, err := cloudlink.LoadIdentity(d.dataRoot)
	if err != nil {
		d.home.phones.whyUnlinked = fmt.Sprintf("phone access is on, but this home's Attn Cloud keys could not be loaded: %v. Move cloud_sign_key and cloud_noise_key out of %s and turn phone access off and on to create new keys; every phone then pairs again", err, d.dataRoot)
		d.logf("cloudlink: %s", d.home.phones.whyUnlinked)
		return
	}
	homeCtx, ok := d.home.Context()
	if !ok {
		return
	}
	d.home.phones.whyUnlinked = ""
	link := cloudlink.New(cloudlink.Config{CloudURL: cloudURL(), HomeName: homeDisplayName(), Identity: identity, Home: phoneHome{d}, PairingLifetime: pairingLifetime()})
	ctx, cancel := context.WithCancel(homeCtx)
	done := make(chan struct{})
	pushes := newPhonePushes(d, link)
	if !d.life.Go("cloudLink", func() {
		defer close(done)
		runJoined(func() { link.Run(ctx) }, func() { pushes.run(ctx) })
	}) {
		cancel()
		return
	}
	d.home.phones.link, d.home.phones.stop, d.home.phones.done, d.home.phones.pushes = link, cancel, done, pushes
	d.registerPhonePush(pushes)
}

func (d *Daemon) stopCloudLink(whyUnlinked string) {
	d.home.phones.mu.Lock()
	stop, done := d.home.phones.stop, d.home.phones.done
	d.home.phones.link, d.home.phones.stop, d.home.phones.done, d.home.phones.pushes = nil, nil, nil, nil
	d.home.phones.whyUnlinked = whyUnlinked
	d.home.phones.mu.Unlock()
	if stop == nil {
		return
	}
	d.unregisterPhonePush()
	stop()
	<-done
}

func (d *Daemon) cloudLink() *cloudlink.Link {
	d.home.phones.mu.Lock()
	defer d.home.phones.mu.Unlock()
	return d.home.phones.link
}

type phoneHome struct{ d *Daemon }

func cloudlinkPairing(p store.PhonePairing) cloudlink.Pairing {
	pairing := cloudlink.Pairing{PhoneID: p.PhoneID, ProfileID: p.ProfileID, PhoneSignPub: p.PhoneSignPub, PhoneNoisePub: p.PhoneNoisePub, Name: p.Name, API: p.API}
	if p.PushKey != nil {
		pairing.PushKey = &cloudlink.PushKey{ID: p.PushKey.ID, Key: p.PushKey.Key}
	}
	return pairing
}

func (h phoneHome) Pairings() ([]cloudlink.Pairing, error) {
	stored, err := h.d.store.PhonePairings()
	if err != nil {
		return nil, err
	}
	pairings := make([]cloudlink.Pairing, 0, len(stored))
	for _, p := range stored {
		pairings = append(pairings, cloudlinkPairing(p))
	}
	return pairings, nil
}

func (h phoneHome) AddPairing(p cloudlink.Pairing) error {
	name := p.Name
	if name == "" {
		name = "Phone " + p.PhoneID[:6]
	}
	if err := h.d.store.AddPhonePairing(store.PhonePairing{PhoneID: p.PhoneID, ProfileID: p.ProfileID, PhoneSignPub: p.PhoneSignPub, PhoneNoisePub: p.PhoneNoisePub, Name: name, CreatedAt: h.d.clock.Wall()}); err != nil {
		return err
	}
	h.d.logf("phones: paired phone %s (%s) with profile %s", p.PhoneID, name, p.ProfileID)
	return nil
}

func (h phoneHome) PushKey(phone cloudlink.Phone, fresh cloudlink.PushKey) (cloudlink.PushKey, error) {
	key, err := h.d.store.PhonePushKey(phone.ID, phone.ProfileID, store.PhonePushKey{ID: fresh.ID, Key: fresh.Key})
	return cloudlink.PushKey{ID: key.ID, Key: key.Key}, err
}

func (h phoneHome) Serve(phone cloudlink.Phone, stream cloudlink.Stream, pushKey cloudlink.PushKey) {
	d := h.d
	d.touchPhonePairing(phone)
	err := d.ServeHomeGateway(HomeGatewayPhone{PhoneID: phone.ID, ProfileID: phone.ProfileID, PushKey: &pushKey}, stream)
	d.touchPhonePairing(phone)
	d.logf("phones: phone %s left profile %s: %v", phone.ID, phone.ProfileID, err)
}

func (d *Daemon) touchPhonePairing(phone cloudlink.Phone) {
	fact := busFact(FactPhonesChanged, phone.ProfileID)
	if err := d.store.TouchPhonePairing(phone.ID, phone.ProfileID, d.clock.Wall(), fact); err != nil {
		d.logf("phones: recording when phone %s was last seen: %v", phone.ID, err)
		d.publishFact(FactPhonesChanged, phone.ProfileID, nil)
		return
	}
	d.announceCommitted()
}

func (h phoneHome) Changed() { h.d.publishFact(FactPhonesChanged, "", nil) }

func (h phoneHome) Logf(format string, args ...any) { h.d.logf(format, args...) }

func (d *Daemon) phonesSnapshot(profileID string) protocol.PhonesUpdatedMessage {
	message := protocol.PhonesUpdatedMessage{
		Event:        protocol.EventPhonesUpdated,
		Link:         protocol.PhoneLink{State: protocol.PhoneLinkStateOff, CloudURL: cloudURL()},
		PairingCodes: []protocol.PhonePairingCode{},
		Pairings:     []protocol.PhonePairing{},
	}
	d.home.phones.mu.Lock()
	whyUnlinked := d.home.phones.whyUnlinked
	d.home.phones.mu.Unlock()
	if whyUnlinked != "" {
		message.Link.Error = protocol.Ptr(whyUnlinked)
	}
	if link := d.cloudLink(); link != nil {
		status := link.Status()
		message.Link.State = protocol.PhoneLinkState(status.State)
		if status.Error != "" {
			message.Link.Error = protocol.Ptr(status.Error)
		}
		if status.HomeID != "" {
			message.Link.HomeID = protocol.Ptr(status.HomeID)
		}
		if profileID != "" {
			for _, pairingCode := range link.PairingCodes() {
				if pairingCode.ProfileID == profileID {
					message.PairingCodes = append(message.PairingCodes, wirePairingCode(pairingCode))
				}
			}
		}
	}
	if profileID == "" {
		return message
	}
	pairings, err := d.store.ForProfile(profileID).ActivePhonePairings(d.clock.Now())
	if err != nil {
		d.logf("phones snapshot: %v", err)
	}
	connected, oldPhoneApps := map[cloudlink.Phone]bool{}, map[cloudlink.Phone]bool{}
	if link := d.cloudLink(); link != nil {
		connected, oldPhoneApps = link.Connected(), link.OldPhoneApps()
	}
	for _, p := range pairings {
		phone := cloudlink.Phone{ID: p.PhoneID, ProfileID: p.ProfileID}
		wire := protocol.PhonePairing{
			DeviceID: p.PhoneID, ProfileID: p.ProfileID, Name: p.Name,
			CreatedAt: p.CreatedAt.UTC().Format(time.RFC3339), LastSeenAt: p.LastSeenAt.UTC().Format(time.RFC3339),
			Connected:   connected[phone],
			OldPhoneApp: optionalTrue(oldPhoneApps[phone]),
			PushDefault: protocol.Ptr(protocol.PhonePushLevel(p.PushDefault)),
			PushPaused:  optionalTrue(p.PushPaused),
		}
		if p.PushPaused && !p.PushPausedUntil.IsZero() {
			wire.PushPausedUntil = protocol.Ptr(p.PushPausedUntil.UTC().Format(time.RFC3339Nano))
		}
		message.Pairings = append(message.Pairings, wire)
	}
	return message
}

func wirePairingCode(pairingCode cloudlink.PairingCode) protocol.PhonePairingCode {
	return protocol.PhonePairingCode{ProfileID: pairingCode.ProfileID, ExpiresAt: pairingCode.ExpiresAt.UTC().Format(time.RFC3339), Qr: pairingCode.QR, OldPhoneApp: optionalTrue(pairingCode.OldPhoneApp)}
}

func (d *Daemon) projectPhones() {
	if d.wsHub == nil {
		return
	}
	d.projectSnapshot(snapshotPhones, func() {
		d.wsHub.PublishPerProfile(func(profileID string) (any, bool) {
			return d.phonesSnapshot(profileID), true
		})
	})
}

func (d *Daemon) registerPhoneCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdPhonesGet, besideClient, servedInRecovery, d.handlePhonesGet).quiet()
	onApp(commands, protocol.CmdPhonePairBegin, besideClient, servedInRecovery, d.handlePhonePairBegin)
	onApp(commands, protocol.CmdPhonePairCancel, besideClient, servedInRecovery, d.handlePhonePairCancel)
	onApp(commands, protocol.CmdPhonePairingRevoke, besideClient, servedInRecovery, d.handlePhonePairingRevoke)
	onApp(commands, protocol.CmdPhonePairingPushPrefsSet, besideClient, servedInRecovery, d.handlePhonePairingPushPrefsSet)
	onApp(commands, protocol.CmdSessionPushBellSet, besideClient, servedInRecovery, d.handleSessionPushBellSet)
	onApp(commands, protocol.CmdSessionPushBellClear, besideClient, servedInRecovery, d.handleSessionPushBellClear)
}

func (d *Daemon) handlePhonesGet(client *wsClient, _ *protocol.PhonesGetMessage) {
	d.sendToClient(client, d.phonesSnapshot(client.selectedProfile()))
}

func (d *Daemon) handlePhonePairBegin(client *wsClient, msg *protocol.PhonePairBeginMessage) {
	result := protocol.PhonePairBeginResultMessage{Event: protocol.EventPhonePairBeginResult, RequestID: msg.RequestID}
	pairingCode, err := d.beginPhonePairing(client, msg.ProfileID)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
		result.PairingCode = &pairingCode
	}
	d.sendToClient(client, result)
}

func (d *Daemon) beginPhonePairing(client *wsClient, profileID string) (protocol.PhonePairingCode, error) {
	link := d.cloudLink()
	if link == nil {
		d.home.phones.mu.Lock()
		whyUnlinked := d.home.phones.whyUnlinked
		d.home.phones.mu.Unlock()
		if whyUnlinked != "" {
			return protocol.PhonePairingCode{}, errors.New(whyUnlinked)
		}
		return protocol.PhonePairingCode{}, errors.New(phoneAccessOff)
	}
	profile, err := d.store.GetProfile(profileID)
	if err != nil || profile.Deleted() {
		return protocol.PhonePairingCode{}, fmt.Errorf("profile %q is not on this home", profileID)
	}
	pairingCode, err := link.NewPairingCode(profile.ID, profile.Name, client)
	if err != nil {
		return protocol.PhonePairingCode{}, err
	}
	select {
	case <-client.gone:
		link.CancelPairingCodesHeldBy(client)
	default:
	}
	return wirePairingCode(pairingCode), nil
}

func (d *Daemon) endPhonePairingCodesHeldBy(client *wsClient) {
	if link := d.cloudLink(); link != nil {
		link.CancelPairingCodesHeldBy(client)
	}
}

func (d *Daemon) handlePhonePairCancel(client *wsClient, msg *protocol.PhonePairCancelMessage) {
	if link := d.cloudLink(); link != nil {
		link.CancelPairingCode(msg.ProfileID)
	}
	d.sendToClient(client, protocol.PhonePairCancelResultMessage{Event: protocol.EventPhonePairCancelResult, RequestID: msg.RequestID, Success: true})
}

func (d *Daemon) handlePhonePairingRevoke(client *wsClient, msg *protocol.PhonePairingRevokeMessage) {
	result := protocol.PhonePairingRevokeResultMessage{Event: protocol.EventPhonePairingRevokeResult, RequestID: msg.RequestID}
	phone := cloudlink.Phone{ID: msg.DeviceID, ProfileID: msg.ProfileID}
	if err := d.removePhonePairing(phone); err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
		d.phonePairingRemoved(phone)
	}
	d.sendToClient(client, result)
}

func (d *Daemon) removePhonePairing(phone cloudlink.Phone) error {
	removed, err := d.profileStore(phone.ProfileID).RemovePhonePairing(phone.ID, busFact(FactPhonesChanged, phone.ProfileID))
	if err == nil && !removed {
		err = fmt.Errorf("phone %s has no pairing with profile %s", phone.ID, phone.ProfileID)
	}
	return err
}

func (d *Daemon) phonePairingRemoved(phone cloudlink.Phone) {
	d.logf("phones: revoked phone %s from profile %s", phone.ID, phone.ProfileID)
	if link := d.cloudLink(); link != nil {
		link.Revoked(phone)
	}
	d.announceCommitted()
}

func parseOptionalRFC3339(raw *string, field string) (*time.Time, error) {
	if raw == nil || strings.TrimSpace(*raw) == "" {
		return nil, nil
	}
	parsed, err := time.Parse(time.RFC3339Nano, strings.TrimSpace(*raw))
	if err != nil {
		return nil, fmt.Errorf("%s must be an RFC3339 timestamp", field)
	}
	utc := parsed.UTC()
	return &utc, nil
}

func (d *Daemon) setPhonePairingPushPrefs(phoneID, profileID string, defaultLevel *string, paused *bool, pausedUntil *time.Time) error {
	now := d.clock.Now()
	ps := d.profileStore(profileID)
	pairings, err := ps.ActivePhonePairings(now)
	if err != nil {
		return err
	}
	var current *store.PhonePairing
	for i := range pairings {
		if pairings[i].PhoneID == phoneID && pairings[i].ProfileID == profileID {
			current = &pairings[i]
			break
		}
	}
	if current == nil {
		return fmt.Errorf("phone %s has no pairing with profile %s", phoneID, profileID)
	}
	nextDefault := current.PushDefault
	if defaultLevel != nil {
		if !store.ValidPhonePushLevel(*defaultLevel) {
			return fmt.Errorf("invalid push level %q", *defaultLevel)
		}
		nextDefault = *defaultLevel
	}
	nextPaused, nextUntil := current.PushPaused, current.PushPausedUntil
	switch {
	case paused != nil && !*paused:
		nextPaused = false
		nextUntil = time.Time{}
	case (paused != nil && *paused) || pausedUntil != nil:
		if pausedUntil != nil {
			if !pausedUntil.After(now) {
				return errors.New("paused_until must be in the future")
			}
			nextUntil = pausedUntil.UTC()
		} else {
			nextUntil = time.Time{}
		}
		nextPaused = true
	}
	updated, err := ps.SetPhonePairingPushPrefs(phoneID, nextDefault, nextPaused, nextUntil, busFact(FactPhonesChanged, profileID))
	if err != nil {
		return err
	}
	if !updated {
		return fmt.Errorf("phone %s has no pairing with profile %s", phoneID, profileID)
	}
	d.announceCommitted()
	return nil
}

func (d *Daemon) setSessionPushBell(profileID, deviceID string, sessionID protocol.SessionID, level string, until *time.Time) error {
	if !store.ValidPhonePushLevel(level) {
		return fmt.Errorf("invalid push level %q", level)
	}
	scope := profileID
	if scope == "" {
		scope, _ = d.store.SessionProfileID(sessionID)
	}
	session := d.profileStore(scope).GetSession(sessionID)
	if session == nil || (profileID != "" && session.ProfileID != profileID) {
		return fmt.Errorf("no live session %s", sessionID)
	}
	var at time.Time
	if until != nil {
		if !until.After(d.clock.Now()) {
			return errors.New("until must be in the future")
		}
		at = until.UTC()
	}
	if err := d.profileStore(session.ProfileID).SetPhonePushBell(store.PhonePushBell{
		ProfileID: session.ProfileID,
		DeviceID:  deviceID,
		SessionID: string(session.ID),
		Level:     level,
		Until:     at,
	}); err != nil {
		return err
	}
	if deviceID == "" {
		d.projectSessionStateChanged(session.ID)
	}
	d.home.homeGateway.nudge()
	return nil
}

func (d *Daemon) clearSessionPushBell(profileID, deviceID string, sessionID protocol.SessionID) (bool, error) {
	scope := profileID
	if scope == "" {
		scope, _ = d.store.SessionProfileID(sessionID)
	}
	session := d.profileStore(scope).GetSession(sessionID)
	if session == nil || (profileID != "" && session.ProfileID != profileID) {
		return false, fmt.Errorf("no live session %s", sessionID)
	}
	removed, err := d.profileStore(session.ProfileID).ClearPhonePushBell(deviceID, string(session.ID))
	if err != nil {
		return false, err
	}
	if removed {
		if deviceID == "" {
			d.projectSessionStateChanged(session.ID)
		}
		d.home.homeGateway.nudge()
	}
	return removed, nil
}

func wireSessionPushBell(bell store.PhonePushBell) *protocol.SessionPushBell {
	out := &protocol.SessionPushBell{Level: protocol.PhonePushLevel(bell.Level)}
	if !bell.Until.IsZero() {
		out.Until = protocol.Ptr(bell.Until.UTC().Format(time.RFC3339Nano))
	}
	return out
}

func (d *Daemon) handlePhonePairingPushPrefsSet(client *wsClient, msg *protocol.PhonePairingPushPrefsSetMessage) {
	result := protocol.PhonePairingPushPrefsSetResultMessage{Event: protocol.EventPhonePairingPushPrefsSetResult, RequestID: msg.RequestID}
	var level *string
	if msg.DefaultLevel != nil {
		s := string(*msg.DefaultLevel)
		level = &s
	}
	until, err := parseOptionalRFC3339(msg.PausedUntil, "paused_until")
	if err == nil {
		err = d.setPhonePairingPushPrefs(msg.DeviceID, msg.ProfileID, level, msg.Paused, until)
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

func (d *Daemon) handleSessionPushBellSet(client *wsClient, msg *protocol.SessionPushBellSetMessage) {
	result := protocol.SessionPushBellSetResultMessage{Event: protocol.EventSessionPushBellSetResult, RequestID: msg.RequestID}
	until, err := parseOptionalRFC3339(msg.Until, "until")
	if err == nil {
		err = d.setSessionPushBell(client.selectedProfile(), "", protocol.TrimID(msg.SessionID), string(msg.Level), until)
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

func (d *Daemon) handleSessionPushBellClear(client *wsClient, msg *protocol.SessionPushBellClearMessage) {
	result := protocol.SessionPushBellClearResultMessage{Event: protocol.EventSessionPushBellClearResult, RequestID: msg.RequestID}
	if _, err := d.clearSessionPushBell(client.selectedProfile(), "", protocol.TrimID(msg.SessionID)); err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}
