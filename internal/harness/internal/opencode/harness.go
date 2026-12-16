// Package opencode runs OpenCode in terminal sessions: one private OpenCode server per profile, which each terminal's
// OpenCode interface attaches to.
package opencode

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"net/url"
	"path/filepath"
	"slices"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/harness"
	recovery "github.com/victorarias/attn/internal/harness/internal/server"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

const (
	ID            = "opencode"
	machineScope  = "\x00machine"
	executableEnv = "ATTN_OPENCODE_EXECUTABLE"
	viewEnv       = "ATTN_OPENCODE_VIEW"
	launchEnv     = "ATTN_OPENCODE_LAUNCH"
)

var (
	errOff       = errors.New("OpenCode terminals are off; turn on opencode_terminal_enabled to run them")
	errNoProfile = errors.New("an OpenCode conversation belongs to a profile, and none was named")
)

type runtime struct {
	host      harness.Host
	terminals harness.HostTerminals

	mu      sync.Mutex
	servers map[string]*server
	views   map[harness.TerminalID]*view
	// compacts is the input of the compact attn asked of each conversation, until its end.
	compacts map[string]string
}

type adapter struct{ r *runtime }

func New(host func(owner string) harness.Host) harness.Adapter {
	h := host(serverAgent)
	return adapter{r: &runtime{host: h, terminals: h.Terminals(), servers: map[string]*server{}, views: map[harness.TerminalID]*view{}, compacts: map[string]string{}}}
}

// Facts are how the terminal adapter runs OpenCode.
func Facts() harness.AdapterFacts {
	return harness.AdapterFacts{
		Options: harness.Options{
			Resume:                true,
			Yolo:                  true,
			AutoApproveUnreviewed: true,
			InitialPrompt:         true,
			LaunchInstructions:    true,
			ModelPin:              true,
			EffortPin:             true,
			ModelEfforts:          true,
		},
		Executable:     harness.Executable{Default: "opencode", Env: executableEnv},
		ModelDiscovery: true,
		ServerTerminal: serverTerminal,
		Caller:         harness.CallerEnv{Scope: ProfileEnv, Conversation: ConversationEnv},
	}
}

func (adapter) Facts() harness.AdapterFacts { return Facts() }

func (r *runtime) enabled() bool {
	return setting.ParseBool(r.host.Setting(setting.OpenCodeTerminalEnabled))
}

func (a adapter) Health(context.Context) harness.Health {
	return a.r.host.ExecutableHealth(ID, harness.Terminal, Facts().Executable, a.r.enabled())
}

func (r *runtime) binary(configured string) (string, error) {
	if configured == "" {
		configured = strings.TrimSpace(r.host.Setting(setting.TerminalExecutable.For(ID)))
	}
	return r.host.Executable(ID, harness.Terminal, Facts().Executable, configured)
}

func (a adapter) Models(ctx context.Context, profile string) (harness.Models, error) {
	if profile == "" {
		profile = machineScope
	}
	defer a.r.hold(profile)()
	at, err := a.r.ensure(ctx, profile, "", "")
	if err != nil {
		return harness.Models{}, err
	}
	return listModels(ctx, at)
}

func listModels(ctx context.Context, at endpoint) (harness.Models, error) {
	listed, err := at.models(ctx)
	if err != nil {
		return harness.Models{}, err
	}
	models := make([]protocol.HarnessModel, 0, len(listed))
	for _, m := range listed {
		model := protocol.HarnessModel{Harness: ID, ID: m.ProviderID + "/" + m.ID, Name: m.Name, Provider: m.ProviderID, Family: protocol.Ptr(m.ID), EffortSupport: protocol.ModelCapabilitySupportUnsupported, Access: protocol.ModelCapabilitySupportUnknown}
		for _, v := range m.Variants {
			model.EffortLevels = append(model.EffortLevels, v.ID)
		}
		if len(model.EffortLevels) > 0 {
			model.EffortSupport = protocol.ModelCapabilitySupportSupported
		}
		models = append(models, model)
	}
	return harness.Models{List: models, Detail: "Models this profile's OpenCode server offers. Listing a model does not confirm account access."}, nil
}

// modelRef splits a launch's opaque model id, provider then the provider's own model id.
func pinnedModel(model, effort string) (*modelRef, error) {
	if model == "" {
		if effort != "" {
			return nil, fmt.Errorf("OpenCode takes an effort only with a model")
		}
		return nil, nil
	}
	provider, id, ok := strings.Cut(model, "/")
	if !ok || provider == "" || id == "" {
		return nil, fmt.Errorf("OpenCode model %q names no provider; pick one from the model list, such as provider/model", model)
	}
	return &modelRef{ProviderID: provider, ID: id, Variant: effort}, nil
}

func (adapter) Plan(req harness.LaunchRequest) (harness.Planned, error) {
	if req.Conversation != "" {
		return harness.Planned{Lifetime: harness.InServer, Conversation: harness.ConversationIs(req.Conversation)}, nil
	}
	return harness.Planned{Lifetime: harness.InServer, Conversation: harness.ConversationIs(rootID(req))}, nil
}

// rootID names the conversation a new session's launch creates, the same for every launch of the session.
func rootID(req harness.LaunchRequest) string {
	sum := sha256.Sum256([]byte(req.Session))
	return "ses_attn" + hex.EncodeToString(sum[:11])
}

func (a adapter) Launch(ctx context.Context, req harness.LaunchRequest) (harness.Command, error) {
	req = req.Normalize(Facts())
	if req.Conversation == "" && !a.r.enabled() {
		return harness.Command{}, errOff
	}
	if err := a.Admit(harness.ConversationRef{Harness: ID, Session: req.Session, Profile: req.Profile, ID: req.Conversation}); err != nil {
		return harness.Command{}, err
	}
	at, err := a.r.ensure(ctx, req.Profile, req.Executable, req.Session)
	if err != nil {
		return harness.Command{}, err
	}
	if err := a.r.writeObserver(); err != nil {
		return harness.Command{}, fmt.Errorf("write attn's OpenCode view observer: %w", err)
	}
	conversation, err := a.r.root(ctx, at, req)
	if err != nil {
		return harness.Command{}, err
	}
	launch, err := a.r.newLaunch(req.Terminal)
	if err != nil {
		return harness.Command{}, err
	}
	socket, err := a.r.openView(req.Terminal, req.Profile, conversation, launch)
	if err != nil {
		return harness.Command{}, err
	}
	argv := []string{at.Binary, "--server", at.URL, "--session", conversation}
	env := append(a.r.viewDirs(req.Profile), "OPENCODE_SERVER_PASSWORD="+at.Password, viewEnv+"="+socket, launchEnv+"="+launch)
	cmd := harness.DirectCommand(executableEnv, at.Binary, argv, env)
	cmd.Executable = at.Binary
	return cmd, nil
}

func (r *runtime) root(ctx context.Context, at endpoint, req harness.LaunchRequest) (string, error) {
	ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	if req.Conversation != "" {
		info, err := at.session(ctx, req.Conversation)
		if errors.Is(err, errNotFound) {
			return "", missing(req.Conversation, req.Profile)
		}
		if err != nil {
			return "", err
		}
		if err := matchApprovals(ctx, at, info, unprompted(req)); err != nil {
			return "", fmt.Errorf("set the OpenCode conversation's approvals: %w", err)
		}
		return info.ID, nil
	}
	model, err := pinnedModel(req.Options.Model, req.Options.Effort)
	if err != nil {
		return "", err
	}
	id, dir := rootID(req), filepath.Clean(req.Dir)
	created, err := at.createSession(ctx, createSession{ID: id, Location: location{Directory: dir}, Model: model, Metadata: map[string]string{"attn": string(req.Session)}, Permissions: approvals(unprompted(req))})
	if err != nil {
		return "", fmt.Errorf("create the OpenCode conversation: %w", err)
	}
	if created.Metadata.Attn != string(req.Session) || created.Location.Directory != dir {
		return "", fmt.Errorf("OpenCode conversation %s already belongs to another launch", id)
	}
	_, served := r.host.ServerTools(toolSubject(req.Profile))
	req.Guidance.AgentTools = served && at.Config == digest(r.serverEnv(r.server(req.Profile)))
	if instructions := req.Guidance.Instructions(); instructions != "" {
		if err := at.synthetic(ctx, id, message{ID: instructionsID(id), Text: instructions}); err != nil {
			return "", fmt.Errorf("give the OpenCode conversation attn's instructions: %w", err)
		}
	}
	if prompt := strings.TrimSpace(req.InitialPrompt); prompt != "" {
		if err := at.prompt(ctx, id, message{ID: "msg_" + strings.TrimPrefix(id, "ses_") + "p", Text: req.InitialPrompt, Resume: true}); err != nil {
			return "", fmt.Errorf("send the initial prompt: %w", err)
		}
	}
	return id, nil
}

func approvals(unprompted bool) []rule {
	if unprompted {
		return everything("allow")
	}
	return []rule{}
}

func unprompted(req harness.LaunchRequest) bool { return req.Options.Yolo || !req.Unattended.IsZero() }

func matchApprovals(ctx context.Context, at endpoint, conversation sessionInfo, unprompted bool) error {
	if slices.Equal(conversation.Permissions, everything("allow")) != unprompted {
		if err := at.setPermissions(ctx, conversation.ID, approvals(unprompted)); err != nil {
			return err
		}
	}
	children, err := at.sessions(ctx, url.Values{"parentID": {conversation.ID}})
	if err != nil {
		return err
	}
	for _, child := range children {
		if err := matchApprovals(ctx, at, child, unprompted); err != nil {
			return err
		}
	}
	return nil
}

// instructionsID is the message that gives conversation id attn's instructions, which its history leaves out.
func instructionsID(conversation string) string {
	return "msg_" + strings.TrimPrefix(conversation, "ses_") + "i"
}

func (a adapter) End(_ context.Context, e harness.Ending) { a.r.idleSoon(e.Profile) }

func (a adapter) Terminal(t harness.TerminalID, e harness.TerminalEvent) {
	switch e := e.(type) {
	case harness.Exited:
		if runsServer(t) {
			a.r.serverExited(t, e)
			return
		}
		a.r.dropped(t)
	case harness.Dropped:
		a.r.dropped(t)
	}
}

func (r *runtime) dropped(t harness.TerminalID) {
	if profile, closed := r.closeView(t); closed {
		r.idleSoon(profile)
	}
}

func (r *runtime) idleSoon(profile string) {
	if profile == "" {
		return
	}
	r.host.Life().Go("opencodeServerIdle", func() { r.release(profile) })
}

func (adapter) Start(context.Context) error { return nil }

func (a adapter) Recover(ctx context.Context, point harness.RecoverPoint) {
	switch point {
	case harness.RecoverProcesses:
		recovery.RecoverProcesses(ctx, a.r.host, "opencode", serverTerminal, a.r.launched,
			func(ctx context.Context, profile string) error {
				ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
				defer cancel()
				_, err := a.r.ensure(ctx, profile, "", "")
				return err
			},
			func(string) {})
	case harness.RecoverViews:
		recovery.RecoverViews(ctx, a.r.host, "opencode", linkKind, func(v harness.TerminalView) error {
			conversation := ""
			if session, ok := a.r.host.Sessions().Showing(v.Terminal); ok {
				conversation = a.r.host.Sessions().Conversation(session)
			}
			_, err := a.r.openView(v.Terminal, v.Profile, conversation, a.r.savedLaunch(v.Terminal))
			return err
		})
		a.r.relaunchOrphans(ctx)
		a.r.mu.Lock()
		profiles := make([]string, 0, len(a.r.servers))
		for profile := range a.r.servers {
			profiles = append(profiles, profile)
		}
		a.r.mu.Unlock()
		for _, profile := range profiles {
			a.r.idleSoon(profile)
		}
	}
}

func (adapter) SettingChanged(string) {}

func (a adapter) Released(profile string) { a.r.release(profile) }

func (a adapter) Stop() {
	a.r.mu.Lock()
	defer a.r.mu.Unlock()
	for _, v := range a.r.views {
		_ = v.server.Close()
	}
}

func (a adapter) Conversations() harness.ConversationStore { return a }

func (a adapter) Admit(ref harness.ConversationRef) error {
	if ref.ID == "" {
		return nil
	}
	for _, s := range a.r.host.Sessions().List() {
		if s.ProfileID != ref.Profile && s.Agent == ID && a.r.host.Sessions().Conversation(s.ID) == ref.ID {
			return fmt.Errorf("OpenCode conversation %s belongs to another profile", ref.ID)
		}
	}
	return nil
}

func (a adapter) Check(ctx context.Context, refs []harness.ConversationRef) map[harness.ConversationRef]harness.Availability {
	out := make(map[harness.ConversationRef]harness.Availability, len(refs))
	for _, ref := range refs {
		err := a.lookup(ctx, ref)
		switch {
		case errors.Is(err, errNotFound):
			out[ref] = harness.Availability{Reason: err.Error()}
		case err != nil:
			out[ref] = harness.Availability{Reason: err.Error(), CheckFailed: true}
		default:
			out[ref] = harness.Availability{Resumable: true}
		}
	}
	return out
}

func (a adapter) Prepare(ctx context.Context, ref harness.ConversationRef) (bool, error) {
	if ref.ID == "" {
		return false, nil
	}
	err := a.lookup(ctx, ref)
	return err == nil, err
}

func (a adapter) lookup(ctx context.Context, ref harness.ConversationRef) error {
	if ref.ID == "" {
		return missing(ref.ID, ref.Profile)
	}
	profile := a.r.profileOf(ref)
	if profile == "" {
		return errNoProfile
	}
	s := a.r.server(profile)
	if _, up := s.endpoint(); !up {
		return nil
	}
	defer a.r.hold(profile)()
	s.ensureMu.Lock()
	at, up := s.endpoint()
	s.ensureMu.Unlock()
	if !up || !a.r.running(ctx, s.terminal) {
		return nil
	}
	ctx, cancel := context.WithTimeout(ctx, serverCallLimit)
	defer cancel()
	pausepoint.At(pausepoint.OpenCodeServerAsking)
	_, err := at.session(ctx, ref.ID)
	if errors.Is(err, errNotFound) {
		return missing(ref.ID, profile)
	}
	return err
}

type missingConversation struct{ conversation, profile string }

func missing(conversation, profile string) error { return missingConversation{conversation, profile} }

func (e missingConversation) Error() string {
	return fmt.Sprintf("OpenCode conversation %s is not in profile %s's OpenCode server", e.conversation, e.profile)
}

func (missingConversation) Is(target error) bool { return target == errNotFound }

func (r *runtime) profileOf(ref harness.ConversationRef) string {
	if ref.Profile != "" {
		return ref.Profile
	}
	if s := r.host.Sessions().Get(ref.Session); s != nil {
		return s.ProfileID
	}
	return ""
}

func (adapter) Activity(context.Context, harness.ConversationRef, string, string) (protocol.TranscriptActivityResult, error) {
	return protocol.TranscriptActivityResult{}, harness.ErrTranscriptUnavailable
}

func (adapter) Version(harness.ConversationRef) string { return "" }

func (adapter) Locate(harness.ConversationRef) string { return "" }

func (adapter) IDFromPath(string) string { return "" }
