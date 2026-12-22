package daemon

import (
	"bufio"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/artifactsnap"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/shortid"
	"github.com/victorarias/attn/internal/store"
)

const (
	artifactIDPrefix     = "art-"
	artifactAddressStart = "attn://artifact/"
	artifactChannel      = "artifact"
	artifactPublishPath  = "/publish"
	artifactPublishMeta  = "Attn-Artifact-Publish"
	artifactPolicy       = "default-src data: blob: 'unsafe-inline' 'unsafe-eval'; form-action 'none'; base-uri 'none'"
)

var (
	artifactNamePattern = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[a-z0-9][a-z0-9-]{0,63}$`) })
	artifactNameRun     = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`[^a-z0-9]+`) })
	artifactHostPattern = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^(attn\.)?(art-[0-9a-z]+)\.localhost$`) })
)

type artifactChanged struct {
	Version   int  `json:"version"`
	Withdrawn bool `json:"withdrawn,omitempty"`
}

type artifactPublish struct {
	Session protocol.SessionID `json:"session"`
	Name    string             `json:"name"`
	States  []string           `json:"states"`
	Width   int                `json:"width"`
}

type artifactRefusal struct {
	Code    string `json:"code"`
	Message string `json:"message"`
	Fix     string `json:"fix,omitempty"`
}

func (d *Daemon) artifactCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"artifact publish":  command.Typed(d.runArtifactPublish),
		"artifact list":     command.Typed(d.runArtifactList),
		"artifact show":     command.Typed(d.runArtifactShow),
		"artifact withdraw": command.Typed(d.runArtifactWithdraw),
	}
}

func artifactsDir(id string) string {
	return filepath.Join(config.DataDir(), "artifacts", id)
}

func artifactFile(id, sha string) string {
	return filepath.Join(artifactsDir(id), sha+".html")
}

func artifactAddress(id string) string { return artifactAddressStart + id }

func artifactSummary(a store.Artifact) protocol.ArtifactSummary {
	latest := a.Latest()
	kept := 0
	for _, v := range a.Versions {
		kept += v.Bytes
	}
	return protocol.ArtifactSummary{
		ID: a.ID, Name: a.Name, Address: artifactAddress(a.ID),
		OwnerSeedID: optionalText(a.Owner.SeedID), OwnerSessionID: optionalText(a.Owner.SessionID),
		Version: latest.Version, Bytes: latest.Bytes, KeptBytes: kept, States: latest.States, Width: optionalInt(latest.Width),
	}
}

func optionalInt(n int) *int {
	if n == 0 {
		return nil
	}
	return &n
}

func artifactName(given, path string) (string, error) {
	if given != "" {
		if !artifactNamePattern().MatchString(given) {
			return "", command.Refuse(command.CodeBadName, "%q is not an artifact name: lowercase letters, digits and dashes, at most 64", given)
		}
		return given, nil
	}
	base := strings.TrimSuffix(filepath.Base(path), filepath.Ext(path))
	name := strings.Trim(artifactNameRun().ReplaceAllString(strings.ToLower(base), "-"), "-")
	if len(name) > 64 {
		name = strings.Trim(name[:64], "-")
	}
	if !artifactNamePattern().MatchString(name) {
		return "", command.Refuse(command.CodeBadName, "the file name %q gives no artifact name; pass one", filepath.Base(path))
	}
	return name, nil
}

func artifactStates(given string) []string {
	if strings.TrimSpace(given) == "" {
		return nil
	}
	states := []string{}
	for _, state := range strings.Split(given, ",") {
		if state = strings.TrimPrefix(strings.TrimSpace(state), "#"); state != "" {
			states = append(states, state)
		}
	}
	return states
}

func (d *Daemon) runArtifactPublish(ctx context.Context, c command.Caller, a command.ArtifactPublishArgs) (any, error) {
	path, found, err := d.callerPath(ctx, c, callerFile("path", a.Path))
	if err != nil {
		return nil, err
	}
	name, err := artifactName(a.Name, path)
	if err != nil {
		return nil, err
	}
	body, warnings, err := artifactsnap.Snapshot(path)
	if err != nil {
		return nil, fmt.Errorf("artifact publish: %w", err)
	}
	if len(body) > artifactsnap.MaxBytes {
		return nil, command.Refuse(command.CodeTooLarge, "max_artifact_bytes=%d (%d MiB), and %s with what it loads holds %d bytes", artifactsnap.MaxBytes, artifactsnap.MaxBytes>>20, filepath.Base(path), len(body))
	}
	if len(body) > artifactsnap.WarnBytes {
		warnings = append(warnings, fmt.Sprintf("the artifact holds %.1f MiB, so it reaches a phone slowly", float64(len(body))/(1<<20)))
	}
	request := artifactPublish{Session: c.Session, Name: name, States: artifactStates(a.States), Width: int(protocol.Deref(a.Width))}
	if len(request.States) > 0 && !bytes.Contains(body, []byte("location.hash")) && !bytes.Contains(body, []byte("hashchange")) {
		warnings = append(warnings, fmt.Sprintf("states %s are given, but the page never reads location.hash, so every state shows the same page", strings.Join(request.States, ",")))
	}
	var result protocol.ArtifactPublishResult
	if d.enrollmentStatus().IsOutpost() {
		result, err = d.publishArtifactOnHome(ctx, request, body)
	} else {
		result, err = d.publishArtifact(request, body)
	}
	if err != nil {
		return nil, err
	}
	result.Warnings = append(warnings, result.Warnings...)
	result.URL = fmt.Sprintf("http://%s.localhost:%d/", result.Artifact.ID, d.httpListener.Addr().(*net.TCPAddr).Port)
	return found.explain(result, nil)
}

func (d *Daemon) callerOwners(session protocol.SessionID) ([]store.ArtifactOwner, error) {
	if session == "" {
		return nil, command.Refuse(command.CodeUsage, "an artifact belongs to the seed a session tends or to the session; run this from an agent's session, or pass --session")
	}
	tended, err := d.seedsTendedBy(command.Caller{Session: session})
	if err != nil {
		return nil, err
	}
	seeds := []store.ArtifactOwner{}
	stake, staked := d.tendedStakeOf(session)
	if staked {
		seeds = append(seeds, store.ArtifactOwner{SeedID: stake.ID})
	}
	for _, id := range tended {
		if !staked || id != stake.ID {
			seeds = append(seeds, store.ArtifactOwner{SeedID: id})
		}
	}
	itself := store.ArtifactOwner{SessionID: string(session)}
	if !staked && len(seeds) > 1 {
		return append([]store.ArtifactOwner{itself}, seeds...), nil
	}
	return append(seeds, itself), nil
}

func (d *Daemon) liveArtifactNamed(session protocol.SessionID, name string) (store.Artifact, store.ArtifactOwner, error) {
	owners, err := d.callerOwners(session)
	if err != nil {
		return store.Artifact{}, store.ArtifactOwner{}, err
	}
	ps := d.profileStore(d.profileOfSession(session))
	for _, owner := range owners {
		a, err := ps.LiveArtifact(owner, name)
		if !errors.Is(err, store.ErrArtifactNotFound) {
			return a, owner, err
		}
	}
	return store.Artifact{}, owners[0], store.ErrArtifactNotFound
}

func (d *Daemon) publishArtifact(p artifactPublish, body []byte) (protocol.ArtifactPublishResult, error) {
	if !d.on(setting.ArtifactsEnabled) {
		return protocol.ArtifactPublishResult{}, setting.ArtifactsEnabled.Refusal()
	}
	_, owner, err := d.liveArtifactNamed(p.Session, p.Name)
	if err != nil && !errors.Is(err, store.ErrArtifactNotFound) {
		return protocol.ArtifactPublishResult{}, err
	}
	id, err := shortid.New(artifactIDPrefix)
	if err != nil {
		return protocol.ArtifactPublishResult{}, err
	}
	sum := sha256.Sum256(body)
	sha := hex.EncodeToString(sum[:])
	keep := func(id string) error {
		if err := os.MkdirAll(artifactsDir(id), 0o700); err != nil {
			return err
		}
		staged := artifactFile(id, sha) + ".new"
		if err := os.WriteFile(staged, body, 0o600); err != nil {
			return err
		}
		return os.Rename(staged, artifactFile(id, sha))
	}
	artifact, unchanged, err := d.store.PublishArtifact(store.ArtifactPublish{
		NewID: id, ProfileID: d.profileOfSession(p.Session), Owner: owner, Name: p.Name, SHA256: sha, Bytes: len(body),
		States: p.States, Width: p.Width, By: string(p.Session), At: d.clock.Wall(),
	}, keep, artifactChangedFact)
	if err != nil {
		return protocol.ArtifactPublishResult{}, err
	}
	warnings := []string{}
	if !unchanged {
		d.announceCommitted()
	} else if latest := artifact.Latest(); p.States != nil && !slices.Equal(p.States, latest.States) || p.Width != 0 && p.Width != latest.Width {
		warnings = append(warnings, "the page is the latest version's, so its states and width stay as they were; a version of new bytes takes new ones")
	}
	return protocol.ArtifactPublishResult{Artifact: artifactSummary(artifact), Unchanged: unchanged, Warnings: warnings}, nil
}

func artifactChangedFact(a store.Artifact) store.BusEvent {
	return busFactJSON(FactArtifactChanged, a.ID, artifactChanged{Version: a.Latest().Version, Withdrawn: !a.WithdrawnAt.IsZero()})
}

func (d *Daemon) callerArtifact(c command.Caller, named string) (store.Artifact, error) {
	notFound := command.Refuse(command.CodeNotFound, "no artifact %s among yours", named)
	if strings.HasPrefix(named, artifactIDPrefix) {
		profile := c.Profile
		if profile == "" {
			caller, err := d.callerProfile(c.Session)
			if err != nil {
				return store.Artifact{}, notFound
			}
			profile = caller.ID
		}
		a, err := d.profileStore(profile).Artifact(named)
		if errors.Is(err, store.ErrArtifactNotFound) || err == nil && !a.WithdrawnAt.IsZero() {
			return store.Artifact{}, notFound
		}
		return a, err
	}
	a, _, err := d.liveArtifactNamed(c.Session, named)
	if errors.Is(err, store.ErrArtifactNotFound) {
		return store.Artifact{}, notFound
	}
	return a, err
}

func (d *Daemon) runArtifactList(_ context.Context, c command.Caller, _ command.ArtifactListArgs) (any, error) {
	profile := c.Profile
	if profile == "" {
		caller, err := d.callerProfile(c.Session)
		if err != nil {
			return nil, err
		}
		profile = caller.ID
	}
	artifacts, err := d.profileStore(profile).LiveArtifacts()
	if err != nil {
		return nil, err
	}
	out := protocol.ArtifactListResult{Artifacts: []protocol.ArtifactSummary{}}
	for _, a := range artifacts {
		out.Artifacts = append(out.Artifacts, artifactSummary(a))
	}
	return out, nil
}

func (d *Daemon) runArtifactShow(_ context.Context, c command.Caller, a command.ArtifactShowArgs) (any, error) {
	artifact, err := d.callerArtifact(c, a.Artifact)
	if err != nil {
		return nil, err
	}
	out := protocol.ArtifactShowResult{Artifact: artifactSummary(artifact), Versions: []protocol.ArtifactVersionSummary{}}
	for _, v := range artifact.Versions {
		out.Versions = append(out.Versions, protocol.ArtifactVersionSummary{
			Version: v.Version, Bytes: v.Bytes, States: v.States, Width: optionalInt(v.Width),
			PublishedBy: optionalText(v.PublishedBy), PublishedAt: v.PublishedAt.Format(time.RFC3339),
		})
	}
	return out, nil
}

func (d *Daemon) mayWithdrawArtifact(session protocol.SessionID, a store.Artifact) bool {
	if session == "" {
		return true
	}
	for _, v := range a.Versions {
		if v.PublishedBy == string(session) {
			return true
		}
	}
	if a.Owner.SeedID == "" {
		return false
	}
	seed, _, err := d.readSeed(a.Owner.SeedID)
	return err == nil && seed.Tender == d.partyOfSession(session)
}

func (d *Daemon) runArtifactWithdraw(_ context.Context, c command.Caller, a command.ArtifactWithdrawArgs) (any, error) {
	artifact, err := d.callerArtifact(c, a.Artifact)
	if err != nil {
		return nil, err
	}
	if !d.mayWithdrawArtifact(c.Session, artifact) {
		return nil, command.Refuse(command.CodeNotYours, "artifact %s is not yours to withdraw: its publisher, the tender of its seed or the user may", artifact.Name)
	}
	withdrawn, err := d.store.WithdrawArtifact(artifact.ID, d.clock.Wall(), artifactChangedFact)
	if err != nil {
		return nil, err
	}
	d.announceCommitted()
	if err := os.RemoveAll(artifactsDir(artifact.ID)); err != nil {
		d.logf("artifact withdraw: remove %s: %v", artifactsDir(artifact.ID), err)
	}
	return protocol.ArtifactWithdrawResult{Artifact: artifactSummary(withdrawn)}, nil
}

func artifactHostID(host string) (id string, page bool, ok bool) {
	match := artifactHostPattern().FindStringSubmatch(normalizeWSHost(host))
	if match == nil {
		return "", false, false
	}
	return match[2], match[1] != "", true
}

func (d *Daemon) artifactHosts(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		id, page, ok := artifactHostID(r.Host)
		switch {
		case !ok:
			next.ServeHTTP(w, r)
		case d.enrollmentStatus().IsOutpost():
			d.relayArtifactToHome(w, r)
		default:
			d.serveArtifactHost(w, r, id, page)
		}
	})
}

func (d *Daemon) serveArtifactHost(w http.ResponseWriter, r *http.Request, id string, page bool) {
	setNoStoreHeaders(w.Header())
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Referrer-Policy", "no-referrer")
	switch {
	case r.URL.Path == "/favicon.ico":
		w.WriteHeader(http.StatusNoContent)
	case page:
		d.serveArtifactPage(w, r, id)
	default:
		d.serveArtifact(w, r, id)
	}
}

func (d *Daemon) servedArtifact(w http.ResponseWriter, id string) (store.Artifact, bool) {
	if !d.on(setting.ArtifactsEnabled) {
		http.Error(w, "artifacts are off: "+setting.ArtifactsEnabled.Refusal().Error(), http.StatusNotFound)
		return store.Artifact{}, false
	}
	artifact, err := d.store.Artifact(id)
	switch {
	case errors.Is(err, store.ErrArtifactNotFound):
		http.Error(w, "no artifact "+id, http.StatusNotFound)
		return store.Artifact{}, false
	case err != nil:
		http.Error(w, err.Error(), http.StatusInternalServerError)
		return store.Artifact{}, false
	case !artifact.WithdrawnAt.IsZero():
		http.Error(w, "artifact "+artifact.Name+" was withdrawn", http.StatusGone)
		return store.Artifact{}, false
	}
	return artifact, true
}

func (d *Daemon) serveArtifact(w http.ResponseWriter, r *http.Request, id string) {
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		http.Error(w, "an artifact's address only serves the artifact", http.StatusMethodNotAllowed)
		return
	}
	artifact, ok := d.servedArtifact(w, id)
	if !ok {
		return
	}
	version := artifact.Latest()
	layered := false
	switch {
	case r.URL.Path == "/":
	case r.URL.Path == "/events":
		d.serveArtifactEvents(w, r, artifact.ProfileID, artifact.ID)
		return
	default:
		number, pinned := strings.CutPrefix(r.URL.Path, "/v/")
		if !pinned {
			number, layered = strings.CutPrefix(r.URL.Path, artifactPickPath)
		}
		if !pinned && !layered {
			http.Error(w, "an artifact's address only serves the artifact", http.StatusNotFound)
			return
		}
		n, err := strconv.Atoi(number)
		if version, ok = artifact.Version(n); err != nil || !ok {
			http.Error(w, fmt.Sprintf("artifact %s has versions 1 to %d", artifact.Name, len(artifact.Versions)), http.StatusNotFound)
			return
		}
	}
	body, err := os.ReadFile(artifactFile(artifact.ID, version.SHA256))
	if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)
		return
	}
	if layered {
		body = withPickLayer(body)
	}
	w.Header().Set("Content-Security-Policy", artifactPolicy)
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Attn-Artifact-Version", strconv.Itoa(version.Version))
	w.Header().Set("Content-Length", strconv.Itoa(len(body)))
	if r.Method == http.MethodGet {
		_, _ = w.Write(body)
	}
}

var artifactReceiverFacts = bus.Filter{"garden.seed.*", FactSessionRegistered, FactSessionReregistered, FactSessionClosed, FactSessionUnregistered, FactSessionRenamed, FactSessionTitleChanged, "crew.*"}

func (d *Daemon) serveArtifactEvents(w http.ResponseWriter, r *http.Request, profileID, id string) {
	ps := d.profileStore(profileID)
	changes := make(chan artifactChanged, 8)
	unsubscribe := d.eventBus.Subscribe(bus.Filter{FactArtifactChanged}, func(ev bus.Event) {
		if ev.Subject != id {
			return
		}
		if change, ok := decodeFact[artifactChanged](d, ev); ok {
			select {
			case changes <- change:
			default:
			}
		}
	})
	defer unsubscribe()
	wake := make(chan struct{}, 1)
	unheed := d.eventBus.Subscribe(artifactReceiverFacts, func(bus.Event) {
		select {
		case wake <- struct{}{}:
		default:
		}
	})
	defer unheed()
	w.Header().Set("Content-Type", "text/event-stream")
	flusher := http.NewResponseController(w)
	var said *artifactReceiverSaid
	sayReceiver := func() bool {
		artifact, err := ps.Artifact(id)
		if err != nil || !artifact.WithdrawnAt.IsZero() {
			return true
		}
		now := d.artifactReceiverSaid(artifact)
		if said != nil && *said == now {
			return true
		}
		said = &now
		data, err := json.Marshal(now)
		if err != nil {
			return false
		}
		_, err = fmt.Fprintf(w, "event: receiver\ndata: %s\n\n", data)
		return err == nil
	}
	send := func(change artifactChanged) bool {
		event := "version"
		if change.Withdrawn {
			event = "withdrawn"
		} else if !sayReceiver() {
			return false
		}
		_, err := fmt.Fprintf(w, "event: %s\ndata: %d\n\n", event, change.Version)
		return err == nil && flusher.Flush() == nil && !change.Withdrawn
	}
	artifact, err := ps.Artifact(id)
	if err != nil {
		return
	}
	if _, err := fmt.Fprintf(w, "event: name\ndata: %s\n\n", artifact.Name); err != nil {
		return
	}
	if !send(artifactChanged{Version: artifact.Latest().Version, Withdrawn: !artifact.WithdrawnAt.IsZero()}) {
		return
	}
	for {
		select {
		case <-r.Context().Done():
			return
		case <-d.life.Context().Done():
			return
		case change := <-changes:
			if !send(change) {
				return
			}
		case <-wake:
			if !sayReceiver() || flusher.Flush() != nil {
				return
			}
		}
	}
}

func (d *Daemon) openArtifactChannel(ctx context.Context) (bridge.Channel, error) {
	home := d.homeBridge()
	if home == nil {
		return nil, errors.New("the home is unreachable, and artifacts are kept there")
	}
	channel, requests, err := home.Open(ctx, artifactChannel, nil)
	if err != nil {
		return nil, err
	}
	goTransport(func() { bridge.DiscardRequests(requests) })
	return channel, nil
}

func (d *Daemon) homeArtifactRoundTrip(r *http.Request) (*http.Response, func(), error) {
	channel, err := d.openArtifactChannel(r.Context())
	if err != nil {
		return nil, nil, err
	}
	return roundTripOverChannel(channel, r)
}

func roundTripOverChannel(channel bridge.Channel, r *http.Request) (*http.Response, func(), error) {
	stop := context.AfterFunc(r.Context(), func() { _ = channel.Close() })
	done := func() {
		stop()
		_ = channel.Close()
	}
	if err := r.Write(channel); err != nil {
		done()
		return nil, nil, err
	}
	reader := bufio.NewReader(channel)
	answer, err := http.ReadResponse(reader, r)
	for err == nil && isInterim(answer.StatusCode) {
		answer, err = http.ReadResponse(reader, r)
	}
	if err != nil {
		done()
		return nil, nil, err
	}
	return answer, done, nil
}

func isInterim(status int) bool {
	return status >= 100 && status < 200 && status != http.StatusSwitchingProtocols
}

func (d *Daemon) relayArtifactToHome(w http.ResponseWriter, r *http.Request) {
	out := r.Clone(r.Context())
	out.RequestURI = ""
	answer, done, err := d.homeArtifactRoundTrip(out)
	if err != nil {
		http.Error(w, "artifact: "+err.Error(), http.StatusBadGateway)
		return
	}
	defer done()
	relayAnswer(w, answer)
}

func relayAnswer(w http.ResponseWriter, answer *http.Response) {
	defer answer.Body.Close()
	for key, values := range answer.Header {
		w.Header()[key] = values
	}
	w.WriteHeader(answer.StatusCode)
	flusher := http.NewResponseController(w)
	buffer := make([]byte, 64<<10)
	for {
		n, err := answer.Body.Read(buffer)
		if n > 0 {
			if _, werr := w.Write(buffer[:n]); werr != nil {
				return
			}
			_ = flusher.Flush()
		}
		if err != nil {
			return
		}
	}
}

func (d *Daemon) publishArtifactOnHome(ctx context.Context, p artifactPublish, body []byte) (protocol.ArtifactPublishResult, error) {
	meta, err := json.Marshal(p)
	if err != nil {
		return protocol.ArtifactPublishResult{}, err
	}
	request, err := http.NewRequestWithContext(ctx, http.MethodPost, "http://home"+artifactPublishPath, strings.NewReader(string(body)))
	if err != nil {
		return protocol.ArtifactPublishResult{}, err
	}
	request.Header.Set(artifactPublishMeta, string(meta))
	answer, done, err := d.homeArtifactRoundTrip(request)
	if err != nil {
		return protocol.ArtifactPublishResult{}, fmt.Errorf("artifact publish: %w", err)
	}
	defer done()
	defer answer.Body.Close()
	if answer.StatusCode != http.StatusOK {
		var refusal artifactRefusal
		if err := json.NewDecoder(answer.Body).Decode(&refusal); err != nil {
			return protocol.ArtifactPublishResult{}, fmt.Errorf("artifact publish: the home answered %s", answer.Status)
		}
		if refusal.Code == "" {
			return protocol.ArtifactPublishResult{}, errors.New(refusal.Message)
		}
		return protocol.ArtifactPublishResult{}, &command.Refusal{Code: refusal.Code, Message: refusal.Message, Fix: refusal.Fix}
	}
	var result protocol.ArtifactPublishResult
	return result, json.NewDecoder(answer.Body).Decode(&result)
}

func (d *Daemon) artifactBridgeHandler(slot *bridgeSessionSlot) func(*bridge.Conn, bridge.NewChannel) {
	return func(_ *bridge.Conn, incoming bridge.NewChannel) {
		session := slot.Get()
		if ok, stopping := session.Serve("artifactRelay", func(ctx context.Context) { d.serveArtifactChannel(ctx, incoming) }); !ok {
			rejectBridgeChannel(incoming, stopping)
		}
	}
}

func (d *Daemon) serveArtifactChannel(ctx context.Context, incoming bridge.NewChannel) {
	served, relay, err := socketPair()
	if err != nil {
		_ = incoming.Reject(bridge.ResourceShortage, err.Error())
		return
	}
	defer relay.Close()
	channel, requests, err := incoming.Accept()
	if err != nil {
		_ = served.Close()
		return
	}
	defer channel.Close()
	goTransport(func() { bridge.DiscardRequests(requests) })
	stop := context.AfterFunc(ctx, func() { _ = relay.Close() })
	defer stop()
	received := make(chan struct{})
	goTransport(func() {
		defer close(received)
		_, _ = io.Copy(relay, channel)
		_ = relay.CloseWrite()
	})
	sent := make(chan struct{})
	goTransport(func() {
		defer close(sent)
		_, _ = io.Copy(channel, relay)
	})
	server := &http.Server{Handler: http.HandlerFunc(d.serveArtifactForOutpost), ConnContext: func(ctx context.Context, _ net.Conn) context.Context { return ctx }}
	_ = server.Serve(newOneConnListener(served))
	<-sent
	_ = channel.Close()
	<-received
}

func (d *Daemon) serveArtifactForOutpost(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Connection", "close")
	if id, page, ok := artifactHostID(r.Host); ok {
		d.serveArtifactHost(w, r, id, page)
		return
	}
	if r.Method != http.MethodPost || r.URL.Path != artifactPublishPath {
		http.Error(w, "the artifact channel serves artifacts and publishes", http.StatusNotFound)
		return
	}
	refuse := func(err error) {
		var refusal *command.Refusal
		answer := artifactRefusal{Message: err.Error()}
		if errors.As(err, &refusal) {
			answer = artifactRefusal{Code: refusal.Code, Message: refusal.Message, Fix: refusal.Fix}
		}
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusUnprocessableEntity)
		_ = json.NewEncoder(w).Encode(answer)
	}
	var p artifactPublish
	if err := json.Unmarshal([]byte(r.Header.Get(artifactPublishMeta)), &p); err != nil {
		refuse(err)
		return
	}
	body, err := io.ReadAll(io.LimitReader(r.Body, artifactsnap.MaxBytes+1))
	if err != nil {
		refuse(err)
		return
	}
	if len(body) > artifactsnap.MaxBytes {
		refuse(command.Refuse(command.CodeTooLarge, "max_artifact_bytes=%d", artifactsnap.MaxBytes))
		return
	}
	result, err := d.publishArtifact(p, body)
	if err != nil {
		refuse(err)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(result)
}
