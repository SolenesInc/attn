package daemon

import (
	"context"
	"fmt"
	"iter"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtin"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionstate"
)

func (d *Daemon) adapt() {
	d.couriers = courier.New(&d.life, hostClock{d: d})
	d.builtins = builtin.All(d.host, d.chats())
	d.pluginHarnesses = builtin.Plugins(d.host(""), pluginHost{d})
}

func (d *Daemon) harnesses() []harness.Harness {
	return append(d.builtinHarnesses(), d.pluginHarnesses.Harnesses()...)
}

// adapters walks every adapter of every harness, with its harness.
func (d *Daemon) adapters() iter.Seq2[harness.Harness, harness.Adapter] {
	return func(yield func(harness.Harness, harness.Adapter) bool) {
		for _, h := range d.harnesses() {
			for _, a := range h.Adapters() {
				if !yield(h, a) {
					return
				}
			}
		}
	}
}

func (d *Daemon) harnessIDs() []string {
	var ids []string
	for _, h := range d.harnesses() {
		ids = append(ids, h.ID)
	}
	return ids
}

func (d *Daemon) builtinHarnesses() []harness.Harness {
	return slices.Clone(d.builtins)
}

// harnessChoices names the harnesses a caller may start work on, for a refusal.
func (d *Daemon) harnessChoices() string {
	var offered []string
	for _, h := range d.harnesses() {
		if slices.ContainsFunc(harness.Kinds, func(k harness.Kind) bool { return d.offered(h.ID, k) }) {
			offered = append(offered, h.ID)
		}
	}
	return "one of " + strings.Join(offered, ", ")
}

func (d *Daemon) harness(id string) (harness.Harness, error) {
	id = strings.TrimSpace(strings.ToLower(id))
	for _, h := range d.harnesses() {
		if h.ID == id {
			return h, nil
		}
	}
	return harness.Harness{}, fmt.Errorf("agent %q is not available", id)
}

// adapter is the adapter that runs harness id in sessions of kind.
func (d *Daemon) adapter(id string, kind harness.Kind) (harness.Adapter, error) {
	h, err := d.harness(id)
	if err != nil {
		return nil, err
	}
	if a := h.Adapter(kind); a != nil {
		return a, nil
	}
	return nil, fmt.Errorf("agent %q does not run in a %s session", h.ID, kind)
}

// adapterOf is the adapter that runs harness id in sessions of kind, or for an agent no harness runs there, the
// adapter of an agent no connected plugin registers.
func (d *Daemon) adapterOf(id harness.ID, kind harness.Kind) harness.Adapter {
	if a, err := d.adapter(id, kind); err == nil {
		return a
	}
	return d.pluginHarnesses.Unconnected(id).Terminal
}

// askedKind is the kind of session a command's flags ask for: a chat with --chat, a terminal when they name a harness
// without it, else none.
func askedKind(chat, namesHarness bool) *protocol.SessionKind {
	switch {
	case chat:
		return protocol.Ptr(harness.Chat)
	case namesHarness:
		return protocol.Ptr(harness.Terminal)
	}
	return nil
}

// kindOf is the session's kind, read from its ledger row once it has closed, else terminal.
func (d *Daemon) kindOf(sessionID protocol.SessionID) harness.Kind {
	if session := d.store.Get(sessionID); session != nil {
		return session.Kind
	}
	if entry := d.store.SessionLedgerEntry(sessionID); entry != nil {
		return entry.Kind
	}
	return harness.Terminal
}

// conversationsOf is the conversation store of the adapter that runs ref's session.
func (d *Daemon) conversationsOf(ref harness.ConversationRef) harness.ConversationStore {
	return d.adapterOf(ref.Harness, d.kindOf(ref.Session)).Conversations()
}

// sessionAdapter is the adapter that runs the session's harness in the session's kind.
func (d *Daemon) sessionAdapter(sessionID protocol.SessionID) harness.Adapter {
	agent, kind, _ := d.store.SessionLifetime(sessionID)
	return d.adapterOf(agent, kind)
}

func (d *Daemon) conversation(sessionID protocol.SessionID) harness.Conversation {
	return d.conversationFor(d.sessionFacts(sessionID))
}

func (d *Daemon) hasChannel(a harness.Adapter) bool {
	_, ok := harness.As[harness.Channel](a)
	return ok
}

func (d *Daemon) channelReach(sessionID protocol.SessionID) harness.Reach {
	result, err := Call[protocol.ClaudeModReachResult](d.life.Context(), d.router(), protocol.ClaudeModReachMessage{Cmd: protocol.CmdClaudeModReach, SessionID: sessionID})
	if err != nil {
		return harness.Reach{Reason: err.Error()}
	}
	return harness.Reach{Up: result.Reachable, Reason: protocol.Deref(result.Reason)}
}

func (d *Daemon) localChannelReach(ctx context.Context, sessionID protocol.SessionID) harness.Reach {
	facts := d.sessionFacts(sessionID)
	channel, ok := harness.As[harness.Channel](d.adapterOf(facts.Harness, facts.Kind))
	if !ok {
		return harness.Reach{}
	}
	return channel.Reach(ctx, facts)
}

func (d *Daemon) readClaudeModReach(ctx context.Context, msg protocol.ClaudeModReachMessage) (protocol.ClaudeModReachResult, error) {
	reach := d.localChannelReach(ctx, msg.SessionID)
	result := protocol.ClaudeModReachResult{Reachable: reach.Up}
	if reach.Reason != "" {
		result.Reason = protocol.Ptr(reach.Reason)
	}
	return result, nil
}

func (d *Daemon) receiveClaudeModReachReport(_ context.Context, msg protocol.ClaudeModReachReportMessage) (struct{}, error) {
	if msg.Change == protocol.ClaudeModReachChangeFirstPollMissed {
		d.tenderResumeModMissed(msg.SessionID, protocol.Deref(msg.Reason))
	} else {
		d.kickSessionInboxAddresses(msg.SessionID)
	}
	return struct{}{}, nil
}

func (d *Daemon) sessionFacts(sessionID protocol.SessionID) harness.SessionFacts {
	facts := harness.SessionFacts{Session: sessionID, Lifetime: d.lifetime(sessionID), Terminal: d.primaryTerminal(sessionID)}
	if session := d.store.Get(sessionID); session != nil {
		facts.Harness, facts.Kind, facts.Profile = session.Agent, session.Kind, session.ProfileID
	}
	conversation := d.store.GetSessionConversation(sessionID)
	facts.Conversation, facts.Path = conversation.NativeID, conversation.TranscriptPath
	run := d.store.GetAgentDriverRun(sessionID)
	facts.Run, facts.RunOwner, facts.Route = run.RunID, run.PluginName, run.Route
	return facts
}

func (d *Daemon) conversationFor(facts harness.SessionFacts) harness.Conversation {
	return d.adapterOf(facts.Harness, facts.Kind).Conversation(facts)
}

func (d *Daemon) harnessOf(id harness.ID) harness.Harness {
	if h, err := d.harness(id); err == nil {
		return h
	}
	return d.pluginHarnesses.Unconnected(id)
}

func (d *Daemon) agentOf(sessionID protocol.SessionID) harness.ID {
	if session := d.store.Get(sessionID); session != nil {
		return session.Agent
	}
	return ""
}

func (d *Daemon) planLaunch(req *spawnRequest, plan *spawnPlan) (harness.Planned, error) {
	if req.isShell {
		return harness.Planned{Lifetime: harness.InTerminal}, nil
	}
	launch := harness.LaunchRequest{Session: req.msg.ID, Terminal: req.terminal, Conversation: req.resumeSessionID, Picker: plan.spawnOpts.ResumePicker, Unattended: req.policy.unattendedLaunch}
	if req.existingSession != nil && !req.policy.fromLedger {
		launch.Lifetime = d.lifetime(req.msg.ID)
	}
	return d.adapterOf(req.agent, req.kind).Plan(launch)
}

func (d *Daemon) startHarnesses(ctx context.Context) {
	for h, a := range d.adapters() {
		if err := a.Start(ctx); err != nil {
			d.logf("%s: %v", h.ID, err)
		}
	}
}

func (d *Daemon) recoverHarnesses(ctx context.Context, point harness.RecoverPoint) {
	for _, a := range d.adapters() {
		a.Recover(ctx, point)
	}
}

func (d *Daemon) stopHarnesses() {
	for _, a := range d.adapters() {
		a.Stop()
	}
}

func (d *Daemon) terminalEvent(t harness.TerminalID, e harness.TerminalEvent) {
	for _, a := range d.adapters() {
		a.Terminal(t, e)
	}
}

func (d *Daemon) callerResolvers() []harness.CallerResolver {
	var resolvers []harness.CallerResolver
	for _, a := range d.adapters() {
		if r, ok := harness.As[harness.CallerResolver](a); ok {
			resolvers = append(resolvers, r)
		}
	}
	return resolvers
}

func (d *Daemon) resolveCaller(t protocol.TerminalID) (session protocol.SessionID, view harness.TerminalID, profile string, ours bool) {
	for _, r := range d.callerResolvers() {
		if session, view, profile, ours = r.ResolveCaller(string(t)); ours {
			return session, view, profile, true
		}
	}
	return "", "", "", false
}

func (d *Daemon) credentialOwner(subject string) harness.CallerResolver {
	for _, r := range d.callerResolvers() {
		if r.OwnsCredential(subject) {
			return r
		}
	}
	return nil
}

func (d *Daemon) runEnded(a harness.Adapter, e harness.RunEnd) {
	if runs, ok := harness.As[harness.Runs](a); ok {
		runs.RunEnded(e)
	}
}

func (d *Daemon) runRoute(facts harness.SessionFacts) (string, bool) {
	if runs, ok := harness.As[harness.Runs](d.adapterOf(facts.Harness, facts.Kind)); ok {
		return runs.Route(facts)
	}
	return "", false
}

func (d *Daemon) endRun(sessionID protocol.SessionID, reason harness.RunEndReason, exitCode *int, signal string) {
	session := d.store.Get(sessionID)
	if session == nil {
		d.logf("run end skipped: session=%s reason=%s no longer in store", sessionID, reason)
		return
	}
	run := d.endAgentDriverRun(sessionID)
	if run.RunID == "" {
		d.logf("run end skipped: session=%s reason=%s has no active run", sessionID, reason)
		return
	}
	d.sessionMonitor(sessionID).ResolveSoon()
	d.runEnded(d.adapterOf(session.Agent, session.Kind), harness.RunEnd{Session: sessionID, Terminal: d.primaryTerminal(sessionID), Owner: run.PluginName, Run: run.RunID, Reason: reason, ExitCode: exitCode, Signal: signal})
}

func (d *Daemon) abortLaunch(sessionID protocol.SessionID) {
	owner, run, launching := d.sessionMonitor(sessionID).AbortLaunch()
	if launching {
		d.runEnded(d.sessionAdapter(sessionID), harness.RunEnd{Session: sessionID, Terminal: d.primaryTerminal(sessionID), Owner: owner, Run: run, Reason: harness.RunLaunchFailed})
	}
}

func (d *Daemon) knowsHarness(id string) bool {
	_, err := d.harness(id)
	return err == nil
}

func (d *Daemon) factsOrNone(id string, kind harness.Kind) harness.AdapterFacts {
	if a, err := d.adapter(id, kind); err == nil {
		return a.Facts()
	}
	return harness.AdapterFacts{}
}

func (d *Daemon) offered(id string, kind harness.Kind) bool {
	a, err := d.adapter(id, kind)
	return err == nil && a.Health(d.life.Context()).Offered
}

func (d *Daemon) signalsOf(agent protocol.SessionAgent, kind harness.Kind) harness.Signals {
	if agent == protocol.SessionAgentShell {
		return sessionstate.Shell
	}
	if a, err := d.adapter(string(agent), kind); err == nil {
		return a.Facts().Signals
	}
	return sessionstate.Unregistered
}

func (d *Daemon) harnessOwnsState(sessionID protocol.SessionID) bool {
	if d.store.GetAgentDriverRun(sessionID).RunID == "" {
		return false
	}
	session := d.store.Get(sessionID)
	return session != nil && d.signalsOf(session.Agent, session.Kind).StateAuthority == harness.StateByHarness
}

func (d *Daemon) executableHealth(id harness.ID, kind harness.Kind, exe harness.Executable, offered bool) harness.Health {
	checking := harness.Health{Installation: harness.Unknown, Offered: offered, Executable: exe.Default, Reason: "checking the login environment for " + d.harnessOf(id).DisplayName}
	if d.capturingLoginEnv() {
		return checking
	}
	executable, err := d.machineExecutableOf(id, kind, exe, "")
	if err != nil {
		if d.loginEnvFailed() {
			return checking
		}
		return harness.Health{Installation: harness.Missing, Offered: offered, Executable: executable, Reason: err.Error()}
	}
	return harness.Health{Installation: harness.Installed, Offered: offered, Executable: executable}
}
