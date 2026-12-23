package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/shortid"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const (
	ventsPruneKind     = "vents_prune"
	ventsPruneInterval = time.Hour
	ventsPruneTimeout  = time.Minute
	ventsRetention     = 30 * 24 * time.Hour
)

type ventLaunch struct {
	Vent         bool
	ToolVents    bool
	Experimental []string
}

func (d *Daemon) launchVentIntent(sessionID protocol.SessionID) ventLaunch {
	if intent, ok := d.store.LaunchIntent(sessionID); ok {
		return ventLaunch{Vent: intent.Vent, ToolVents: intent.ToolVents, Experimental: intent.Experimental}
	}
	vent := d.analyticsEnabled()
	return ventLaunch{Vent: vent, ToolVents: vent && d.toolVentsEnabled(), Experimental: d.experimentalSettingsOn()}
}

func (v ventLaunch) applyTo(intent *store.LaunchIntent) {
	intent.Vent, intent.ToolVents, intent.Experimental = v.Vent, v.ToolVents, v.Experimental
}

func (d *Daemon) toolVentsEnabled() bool {
	return d.on(setting.AnalyticsToolVents)
}

func (d *Daemon) experimentalSettingsOn() []string {
	on := []string{}
	for _, spec := range setting.All() {
		if spec.Stage == setting.Experimental && setting.ParseBool(d.settingValue(spec, spec.Key, nil, "")) {
			on = append(on, spec.Key)
		}
	}
	return on
}

func (d *Daemon) vent(sessionID protocol.SessionID, kind protocol.VentKind, text string) (protocol.Vent, error) {
	vent, err := d.recordVent(sessionID, kind, text)
	if err != nil {
		return protocol.Vent{}, err
	}
	if vent.Kind == protocol.VentKindAttn && d.analyticsSharing() && d.on(setting.AnalyticsShareVents) {
		if err := d.queueVentRecord(vent); err != nil {
			d.logf("vent %s: queueing its record: %v", vent.ID, err)
		} else {
			vent.Queued = true
		}
	}
	d.announceCommitted()
	return vent.wire(), nil
}

func (d *Daemon) queueVentRecord(vent storedVent, facts ...store.BusEvent) error {
	if vent.Kind != protocol.VentKindAttn {
		return fmt.Errorf("vent %s is about the agent's other tools, so it stays on this machine. File it under attn first if it is about attn", vent.ID)
	}
	record, err := vent.record()
	if err != nil {
		return err
	}
	if line, err := json.Marshal(record); err != nil {
		return err
	} else if len(line) > analytics.RecordLineLimit {
		return fmt.Errorf("vent %s cannot be sent: attn-ingest takes records of up to %d bytes, and this vent's record is %d", vent.ID, analytics.RecordLineLimit, len(line))
	}
	switch queued, err := d.store.QueueVentRecord(vent.ID, record, vent.Context.Build, facts...); {
	case errors.Is(err, store.ErrVentSent):
		return fmt.Errorf("vent %s was already sent", vent.ID)
	case err != nil:
		return err
	case !queued && !vent.WithdrawnAt.IsZero():
		return fmt.Errorf("vent %s was withdrawn by its agent, so there is nothing to send", vent.ID)
	}
	return nil
}

func (d *Daemon) unqueueVentRecord(id string, facts ...store.BusEvent) (bool, error) {
	d.home.analyticsUpload.run.Lock()
	defer d.home.analyticsUpload.run.Unlock()
	unqueued, err := d.store.UnqueueVentRecord(id, facts...)
	if errors.Is(err, store.ErrVentSent) {
		return false, fmt.Errorf("vent %s was already sent to attn's maintainers, so it cannot be kept here", id)
	}
	return unqueued, err
}

func (d *Daemon) registerVentCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdSetVentSend, besideClient, servedInRecovery, d.handleSetVentSend)
	onApp(commands, protocol.CmdSetVentKind, besideClient, servedInRecovery, d.handleSetVentKind)
	onApp(commands, protocol.CmdSetVentDismissed, holdsClient, servedInRecovery, d.handleSetVentDismissed)
	onApp(commands, protocol.CmdPlantVentSeed, holdsClient, servedInRecovery, d.handlePlantVentSeed)
	onApp(commands, protocol.CmdUnplantVentSeed, holdsClient, servedInRecovery, d.handleUnplantVentSeed)
}

func (d *Daemon) handleSetVentSend(client *wsClient, msg *protocol.SetVentSendMessage) {
	result := protocol.SetVentSendResultMessage{Event: protocol.EventSetVentSendResult, RequestID: msg.RequestID, VentID: msg.VentID}
	if err := d.setVentSend(strings.TrimSpace(msg.VentID), msg.Send, client.selectedProfile()); err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

func (d *Daemon) setVentSend(id string, send bool, profileID string) error {
	vent, err := d.profileVent(id, profileID)
	if err != nil {
		return err
	}
	stored := storedVent{vent}
	fact := busFact(FactVentChanged, id)
	if send {
		if vent.Queued {
			return nil
		}
		if err := d.queueVentRecord(stored, fact); err != nil {
			return err
		}
	} else if unqueued, err := d.unqueueVentRecord(id, fact); err != nil || !unqueued {
		return err
	}
	d.announceCommitted()
	return nil
}

func (d *Daemon) handleSetVentKind(client *wsClient, msg *protocol.SetVentKindMessage) {
	result := protocol.SetVentKindResultMessage{Event: protocol.EventSetVentKindResult, RequestID: msg.RequestID, VentID: msg.VentID}
	if err := d.setVentKind(strings.TrimSpace(msg.VentID), msg.Kind, client.selectedProfile()); err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

func (d *Daemon) setVentKind(id string, kind protocol.VentKind, profileID string) error {
	if kind != protocol.VentKindAttn && kind != protocol.VentKindTools {
		return fmt.Errorf("%q is not a vent kind: use attn or tools", kind)
	}
	if _, err := d.profileVent(id, profileID); err != nil {
		return err
	}
	fact := busFact(FactVentChanged, id)
	d.home.analyticsUpload.run.Lock()
	changed, err := d.profileStore(profileID).SetVentKind(id, kind, fact)
	d.home.analyticsUpload.run.Unlock()
	switch {
	case errors.Is(err, store.ErrVentSent):
		return protocol.Refuse(protocol.RefusalWrongState, "vent %s was already sent to attn's maintainers, so its kind stays attn", id)
	case err != nil || !changed:
		return err
	}
	d.announceCommitted()
	return nil
}

func (d *Daemon) announceVentSends(vents []store.Vent) {
	if len(vents) == 0 {
		return
	}
	facts := make([]bus.Event, len(vents))
	for i, vent := range vents {
		facts[i] = bus.Event{Name: FactVentChanged, Subject: vent.ID}
	}
	d.publishFacts(facts)
}

func (d *Daemon) recordVent(sessionID protocol.SessionID, kind protocol.VentKind, text string) (storedVent, error) {
	profileID, err := d.store.SessionProfileID(sessionID)
	var session *protocol.Session
	if err == nil {
		session = d.profileStore(profileID).GetSession(sessionID)
	}
	if sessionID == "" || session == nil {
		return storedVent{}, errSessionNotLive(sessionID)
	}
	if !d.analyticsEnabled() {
		return storedVent{}, errors.New("usage analytics is off, so attn records no vents. Keep working")
	}
	launch := d.launchVentIntent(sessionID)
	if !launch.Vent {
		return storedVent{}, errors.New("this session launched while usage analytics was off, so it cannot vent. Keep working")
	}
	switch kind {
	case protocol.VentKindAttn:
	case protocol.VentKindTools:
		if !d.toolVentsEnabled() || !launch.ToolVents {
			return storedVent{}, fmt.Errorf("tool vents are off for this session (%s), so it vents only about attn itself. Keep working", setting.AnalyticsToolVents)
		}
	default:
		return storedVent{}, fmt.Errorf("%q is not a vent kind: a vent is about attn or about your other tools", kind)
	}
	text = strings.TrimSpace(text)
	if text == "" {
		return storedVent{}, errors.New("the vent is empty: say what happened, what you expected and what you did instead")
	}
	if len(text) > analytics.VentTextLimit {
		return storedVent{}, fmt.Errorf("the limit is %d bytes of text, and this vent has %d. Keep it to what happened, what you expected and what you did instead", analytics.VentTextLimit, len(text))
	}
	id, err := shortid.New("v-")
	if err != nil {
		return storedVent{}, err
	}
	vent := storedVent{store.Vent{
		ID: id, ProfileID: session.ProfileID, SessionID: sessionID, Kind: kind, Text: text,
		Turn:      fmt.Sprintf("%d:%d", d.startedAt.UnixNano(), d.monitorRun(sessionID)),
		Context:   d.ventContext(session),
		CreatedAt: d.clock.Wall(),
	}}
	var taken *store.VentTurnTakenError
	switch err := d.store.AddVent(vent.Vent, busFact(FactVentChanged, vent.ID)); {
	case errors.As(err, &taken):
		return storedVent{}, protocol.Refuse(protocol.RefusalLimit, "the limit is 1 vent per turn, and this turn already has %s. Withdraw it ({attn vent withdraw %s}) and send one vent that covers both", taken.VentID, taken.VentID)
	case err != nil:
		return storedVent{}, err
	}
	return vent, nil
}

func (d *Daemon) ventContext(session *protocol.Session) protocol.VentContext {
	intent, _ := d.store.LaunchIntent(session.ID)
	context := protocol.VentContext{
		SessionLabel: session.Label,
		Harness:      session.Agent,
		Build:        d.analyticsBuild(),
		Experimental: d.launchVentIntent(session.ID).Experimental,
	}
	if context.Experimental == nil {
		context.Experimental = []string{}
	}
	models := d.sessionModels(session, intent)
	if models.reported != "" {
		context.Model = &models.reported
	}
	if models.requested != "" {
		context.ModelRequested = &models.requested
	}
	if seed, ok := d.gardenDispatchCrown(session.ID); ok && seed != "" {
		context.SeedID = &seed
	}
	if file := d.openInspectableTranscript(session.ID, session.Agent); file != nil {
		if info, err := file.Stat(); err == nil {
			context.Transcript = &protocol.VentTranscript{Path: file.Name(), Bytes: int(info.Size())}
		}
		file.Close()
	}
	ref := harness.ConversationRef{Harness: session.Agent, Session: session.ID}
	if version := d.adapterOf(session.Agent, session.Kind).Conversations().Version(ref); version != "" {
		context.HarnessVersion = &version
	}
	return context
}

type sessionModels struct {
	reported  string
	requested string
}

func (d *Daemon) sessionModels(session *protocol.Session, intent store.LaunchIntent) sessionModels {
	reported, err := d.store.SessionMainLoopModel(session.ID)
	if err != nil {
		d.logf("session %s: reading the main loop's model: %v", session.ID, err)
	}
	requested := intent.Model
	if _, launch, err := d.storedLaunchRequest(session.ID); requested == "" && err == nil {
		requested = protocol.Deref(launch.Spawn.Model)
	}
	return sessionModels{reported: reported, requested: requested}
}

func (d *Daemon) withdrawVent(sessionID protocol.SessionID, id string) (protocol.VentWithdrawResult, error) {
	id = strings.TrimSpace(id)
	fact := busFact(FactVentChanged, id)
	d.home.analyticsUpload.run.Lock()
	withdrawn, err := d.store.WithdrawVent(sessionID, id, d.clock.Wall(), fact)
	d.home.analyticsUpload.run.Unlock()
	if err != nil {
		return protocol.VentWithdrawResult{}, err
	}
	if !withdrawn {
		return protocol.VentWithdrawResult{}, fmt.Errorf("%s is not a vent this session can withdraw", id)
	}
	d.announceCommitted()
	return protocol.VentWithdrawResult{ID: id}, nil
}

func (d *Daemon) handleSetVentDismissed(client *wsClient, msg *protocol.SetVentDismissedMessage) {
	result := protocol.SetVentDismissedResultMessage{Event: protocol.EventSetVentDismissedResult, RequestID: msg.RequestID, VentID: msg.VentID}
	if err := d.setVentDismissed(msg, client.selectedProfile()); err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

func (d *Daemon) profileVent(id, profileID string) (store.Vent, error) {
	vent, err := d.profileStore(profileID).Vent(id)
	if errors.Is(err, store.ErrVentNotFound) || (err == nil && vent.ProfileID != profileID) {
		return store.Vent{}, fmt.Errorf("no vent %s in this profile", id)
	}
	return vent, err
}

func (d *Daemon) setVentDismissed(msg *protocol.SetVentDismissedMessage, profileID string) error {
	id := strings.TrimSpace(msg.VentID)
	if _, err := d.profileVent(id, profileID); err != nil {
		return err
	}
	fact := busFact(FactVentChanged, id)
	changed, err := d.profileStore(profileID).SetVentDismissed(id, msg.Dismissed, d.clock.Wall(), fact)
	if err != nil || !changed {
		return err
	}
	d.announceCommitted()
	return nil
}

func (d *Daemon) handlePlantVentSeed(client *wsClient, msg *protocol.PlantVentSeedMessage) {
	result := protocol.PlantVentSeedResultMessage{Event: protocol.EventPlantVentSeedResult, RequestID: msg.RequestID, VentID: msg.VentID}
	if seed, err := d.plantVentSeed(strings.TrimSpace(msg.VentID), client.selectedProfile(), client.caller); err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Seed = &seed
		result.Success = true
	}
	d.sendToClient(client, result)
}

func (d *Daemon) plantVentSeed(id, profileID string, by who.Actor) (protocol.Seed, error) {
	vent, err := d.profileVent(id, profileID)
	switch {
	case err != nil:
		return protocol.Seed{}, err
	case !vent.WithdrawnAt.IsZero():
		return protocol.Seed{}, fmt.Errorf("vent %s was withdrawn by its agent, so there is nothing to plant", id)
	case vent.PlantedSeedID != "":
		return protocol.Seed{}, fmt.Errorf("vent %s already planted seed %s", id, vent.PlantedSeedID)
	}
	stored := storedVent{vent}
	seed, _, err := d.plantSeedRequest(context.Background(), &seedPlantRequest{ProfileID: &vent.ProfileID, Title: stored.seedTitle(), Body: protocol.Ptr(stored.seedBody())}, by)
	if err != nil {
		return protocol.Seed{}, fmt.Errorf("seed plant: %w", err)
	}
	fact := busFact(FactVentChanged, id)
	updated, err := d.profileStore(profileID).SetVentPlanted(id, seed.ID, fact)
	if err != nil {
		return protocol.Seed{}, fmt.Errorf("planted %s but could not link it to vent %s: %w", seed.ID, id, err)
	}
	if updated {
		d.announceCommitted()
	}
	return seed, nil
}

const ventUnplantReason = "Planted from a vent by mistake"

func (d *Daemon) handleUnplantVentSeed(client *wsClient, msg *protocol.UnplantVentSeedMessage) {
	result := protocol.UnplantVentSeedResultMessage{Event: protocol.EventUnplantVentSeedResult, RequestID: msg.RequestID, VentID: msg.VentID}
	if err := d.unplantVentSeed(strings.TrimSpace(msg.VentID), client.selectedProfile()); err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

func (d *Daemon) unplantVentSeed(id, profileID string) error {
	vent, err := d.profileVent(id, profileID)
	if err != nil {
		return err
	}
	if vent.PlantedSeedID == "" {
		return fmt.Errorf("vent %s has no planted seed", id)
	}
	if _, _, err := d.applySeedTransition(vent.PlantedSeedID, garden.VerbWither, garden.Ask{Reason: ventUnplantReason}); err != nil {
		return fmt.Errorf("withering %s: %w", vent.PlantedSeedID, err)
	}
	fact := busFact(FactVentChanged, id)
	cleared, err := d.profileStore(profileID).ClearVentPlanted(id, vent.PlantedSeedID, fact)
	if err != nil {
		return err
	}
	if cleared {
		d.announceCommitted()
	}
	return nil
}

func (d *Daemon) announceDeletedVents(vents []store.Vent) {
	if len(vents) == 0 {
		return
	}
	d.announceCommitted()
}

func (d *Daemon) projectVents() {
	if d.store == nil || d.wsHub == nil {
		return
	}
	d.projectSnapshot(snapshotVents, func() {
		d.wsHub.PublishPerProfile(func(profileID string) (any, bool) {
			return d.ventsSnapshot(profileID), true
		})
	})
}

func (d *Daemon) ventsSnapshot(profileID string) *protocol.VentsUpdatedMessage {
	message := &protocol.VentsUpdatedMessage{Event: protocol.EventVentsUpdated, ProfileID: profileID, Vents: []protocol.Vent{}}
	if profileID == "" {
		return message
	}
	vents, err := d.store.Vents(profileID)
	if err != nil {
		d.logf("vents snapshot for profile %s: %v", profileID, err)
		return message
	}
	for _, vent := range vents {
		message.Vents = append(message.Vents, storedVent{vent}.wire())
	}
	return message
}

func (d *Daemon) ventsPruneHandler(_ context.Context, _ *jobs.Job) (any, error) {
	pruned, err := d.store.PruneVents(d.clock.Wall().Add(-ventsRetention), FactVentChanged)
	if err != nil {
		return nil, fmt.Errorf("pruning vents: %w", err)
	}
	d.announceDeletedVents(pruned)
	return map[string]any{"pruned": len(pruned)}, nil
}

type storedVent struct{ store.Vent }

type ventRecordProps struct {
	Text           string          `json:"text"`
	Harness        string          `json:"harness"`
	HarnessVersion string          `json:"harness_version,omitempty"`
	Model          string          `json:"model,omitempty"`
	ModelRequested string          `json:"model_requested,omitempty"`
	Turn           string          `json:"turn"`
	Experimental   []string        `json:"experimental"`
	Build          analytics.Build `json:"build"`
}

func (v storedVent) record() (analytics.Record, error) {
	props, err := json.Marshal(ventRecordProps{
		Text:           v.Text,
		Harness:        v.Context.Harness,
		HarnessVersion: protocol.Deref(v.Context.HarnessVersion),
		Model:          protocol.Deref(v.Context.Model),
		ModelRequested: protocol.Deref(v.Context.ModelRequested),
		Turn:           v.Turn,
		Experimental:   v.Context.Experimental,
		Build:          v.Context.Build,
	})
	return analytics.Record{Stream: analytics.StreamVent, Name: "vent", At: v.CreatedAt.UTC(), Props: props}, err
}

const ventSeedTitleRunes = 100

func (v storedVent) seedTitle() string {
	line, _, _ := strings.Cut(v.Text, "\n")
	line = strings.TrimSpace(line)
	if utf8.RuneCountInString(line) <= ventSeedTitleRunes {
		return line
	}
	cut := string([]rune(line)[:ventSeedTitleRunes])
	if space := strings.LastIndex(cut, " "); space > len(cut)/2 {
		cut = cut[:space]
	}
	return cut + "…"
}

func (v storedVent) seedBody() string {
	agent := strings.Join(nonEmpty(v.Context.Harness, protocol.Deref(v.Context.HarnessVersion)), " ")
	if model := modelLabel(protocol.Deref(v.Context.Model), protocol.Deref(v.Context.ModelRequested)); model != "" {
		agent += " · " + model
	}
	build := strings.Join(nonEmpty(v.Context.Build.Channel, v.Context.Build.Version, v.Context.Build.Commit), " ")
	if v.Context.Build.Dirty {
		build += ", uncommitted changes"
	}
	lines := []string{
		v.Text, "", "## Context", "",
		fmt.Sprintf("- Vent: %s, %s", v.ID, v.CreatedAt.UTC().Format(time.RFC3339)),
		"- Session: " + v.Context.SessionLabel,
		"- Agent: " + agent,
		"- Build: " + build,
	}
	if seed := protocol.Deref(v.Context.SeedID); seed != "" {
		lines = append(lines, "- Stake seed: "+seed)
	}
	if len(v.Context.Experimental) > 0 {
		lines = append(lines, "- Experimental: "+strings.Join(v.Context.Experimental, ", "))
	}
	return strings.Join(lines, "\n")
}

func modelLabel(reported, requested string) string {
	switch {
	case requested == "" || requested == reported:
		return reported
	case reported == "":
		return "requested " + requested
	}
	return reported + " (requested " + requested + ")"
}

func nonEmpty(values ...string) []string {
	kept := values[:0:0]
	for _, value := range values {
		if value != "" {
			kept = append(kept, value)
		}
	}
	return kept
}

func (v storedVent) wire() protocol.Vent {
	wire := protocol.Vent{ID: v.ID, SessionID: v.SessionID, Kind: v.Kind, Text: v.Text, Context: v.Context, CreatedAt: v.CreatedAt.UTC().Format(time.RFC3339Nano)}
	if !v.WithdrawnAt.IsZero() {
		wire.WithdrawnAt = protocol.Ptr(v.WithdrawnAt.UTC().Format(time.RFC3339Nano))
	}
	if !v.DismissedAt.IsZero() {
		wire.DismissedAt = protocol.Ptr(v.DismissedAt.UTC().Format(time.RFC3339Nano))
	}
	if v.PlantedSeedID != "" {
		wire.PlantedSeedID = protocol.Ptr(v.PlantedSeedID)
	}
	switch {
	case !v.SentAt.IsZero():
		wire.Send = protocol.Ptr(protocol.VentSendSent)
	case v.Queued:
		wire.Send = protocol.Ptr(protocol.VentSendQueued)
	}
	return wire
}

func (d *Daemon) monitorRun(session protocol.SessionID) uint64 {
	view, _ := d.sessionRuntimeView(session)
	return view.Run.V
}
