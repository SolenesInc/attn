package daemon

import (
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

const delegationFirstTurnTimeout = 90 * time.Second

const DelegationFirstTurnTimer stepclock.Name = "delegation-first-turn"

const seedNoteScreenMaxBytes = garden.MaxNoteBytes / 2

var errDelegationInterrupted = errors.New("the daemon stopped before the delegate's first turn")

type launchOutcome struct {
	startedAt       time.Time
	exit            *store.SessionExitScreen
	relaunchFailure string
	unconfirmed     string
	interrupted     bool
}

type launchWatch struct {
	done    chan struct{}
	outcome launchOutcome
}

func (d *Daemon) watchLaunch(sessionID protocol.SessionID) *launchWatch {
	watch := &launchWatch{done: make(chan struct{})}
	d.home.launchWatchMu.Lock()
	if d.home.launchWatches == nil {
		d.home.launchWatches = make(map[protocol.SessionID]*launchWatch)
	}
	d.home.launchWatches[sessionID] = watch
	d.home.launchWatchMu.Unlock()
	return watch
}

func (d *Daemon) forgetLaunchWatch(sessionID protocol.SessionID, watch *launchWatch) {
	d.home.launchWatchMu.Lock()
	if d.home.launchWatches[sessionID] == watch {
		delete(d.home.launchWatches, sessionID)
	}
	d.home.launchWatchMu.Unlock()
}

func (d *Daemon) resolveLaunchWatch(sessionID protocol.SessionID, outcome launchOutcome) {
	d.claimLaunchWatch(sessionID).settle(outcome)
}

func (d *Daemon) claimLaunchWatch(sessionID protocol.SessionID) *launchWatch {
	d.home.launchWatchMu.Lock()
	defer d.home.launchWatchMu.Unlock()
	watch := d.home.launchWatches[sessionID]
	delete(d.home.launchWatches, sessionID)
	return watch
}

func (w *launchWatch) settle(outcome launchOutcome) {
	if w != nil {
		w.outcome = outcome
		close(w.done)
	}
}

func (d *Daemon) noteLaunchStarted(sessionID protocol.SessionID) {
	d.resolveLaunchWatch(sessionID, launchOutcome{startedAt: time.Now()})
}

func (d *Daemon) noteLaunchExited(sessionID protocol.SessionID, exit sessionmonitor.Exit) {
	d.resolveLaunchWatch(sessionID, launchOutcome{exit: d.exitScreenOrBare(sessionID, exit)})
}

func (d *Daemon) noteRelaunchFailed(sessionID protocol.SessionID, cause error) {
	d.resolveLaunchWatch(sessionID, launchOutcome{
		exit:            &store.SessionExitScreen{SessionID: sessionID, ExitCode: 1},
		relaunchFailure: fmt.Sprintf("could not relaunch the agent's terminal: %v", cause),
	})
}

func (d *Daemon) exitScreenOrBare(sessionID protocol.SessionID, exit sessionmonitor.Exit) *store.SessionExitScreen {
	if saved := d.store.GetSessionExitScreen(sessionID); saved != nil {
		return saved
	}
	return &store.SessionExitScreen{SessionID: sessionID, ExitCode: exit.Code, ExitSignal: exit.Signal}
}

func (d *Daemon) awaitDelegatedLaunch(sessionID protocol.SessionID, watch *launchWatch) launchOutcome {
	if !d.home.delegationWaitsForFirstTurn {
		defer d.forgetLaunchWatch(sessionID, watch)
		if watch.settled() {
			return watch.outcome
		}
		return launchOutcome{}
	}
	wait := delegationFirstTurnTimeout
	if launched := d.store.SessionLaunchedAt(sessionID); !launched.IsZero() {
		wait = min(wait, max(0, wait-time.Since(launched)))
	}
	timer := d.clock.NewTimer(DelegationFirstTurnTimer, wait)
	defer timer.Stop()
	if outcome, settled := d.awaitLaunch(sessionID, watch, timer.C()); settled {
		return outcome
	}
	d.logf("delegation first turn unconfirmed: session=%s no harness report within %s", sessionID, delegationFirstTurnTimeout)
	return launchOutcome{unconfirmed: fmt.Sprintf(
		"no turn reported by the agent within %s; the session is up, `attn agent peek %s` shows its pane",
		delegationFirstTurnTimeout, shortSessionID(sessionID))}
}

func (d *Daemon) awaitLaunch(sessionID protocol.SessionID, watch *launchWatch, giveUp <-chan time.Time) (launchOutcome, bool) {
	defer d.forgetLaunchWatch(sessionID, watch)
	if watch.settled() {
		return watch.outcome, true
	}
	select {
	case <-watch.done:
		return watch.outcome, true
	case <-giveUp:
		return launchOutcome{}, false
	case <-d.life.Done():
		return launchOutcome{interrupted: true}, true
	}
}

func launchExitError(agent string, sessionID protocol.SessionID, exit *store.SessionExitScreen) error {
	var b strings.Builder
	fmt.Fprintf(&b, "%s exited with %s before its first turn (session %s)", agent, describeExit(exit), shortSessionID(sessionID))
	if exit.ExitCode != 0 || exit.ExitSignal != "" {
		fmt.Fprintf(&b, "; `attn agent peek %s` shows what it left", shortSessionID(sessionID))
	}
	if text := strings.TrimRight(exit.Text, "\n"); text != "" {
		b.WriteString("\nscreen at exit:\n")
		for _, line := range strings.Split(text, "\n") {
			b.WriteString("  " + line + "\n")
		}
	}
	return delegateExitedError{strings.TrimRight(b.String(), "\n")}
}

type delegateExitedError struct{ message string }

func (e delegateExitedError) Error() string { return e.message }

func describeExit(exit *store.SessionExitScreen) string {
	if exit.ExitSignal != "" {
		return fmt.Sprintf("code %d (%s)", exit.ExitCode, exit.ExitSignal)
	}
	return fmt.Sprintf("code %d", exit.ExitCode)
}

func (d *Daemon) noteDelegatedExitOnSeed(seedID string, agent string, sessionID protocol.SessionID, exit *store.SessionExitScreen) {
	if strings.TrimSpace(seedID) == "" {
		return
	}
	var b strings.Builder
	fmt.Fprintf(&b, "The delegated agent (%s) exited with %s before starting its first turn, so nothing here was worked on. Session: %s.", agent, describeExit(exit), sessionID)
	if exit.ExitCode != 0 || exit.ExitSignal != "" {
		fmt.Fprintf(&b, " `attn agent peek %s` shows the screen it left.", shortSessionID(sessionID))
	}
	if text := seedNoteScreenTail(exit.Text); text != "" {
		b.WriteString("\n\nScreen at exit:\n\n")
		for _, line := range strings.Split(text, "\n") {
			b.WriteString("    " + line + "\n")
		}
	}
	if _, err := d.appendSeedNote(seedID, strings.TrimRight(b.String(), "\n"), d.partyOfSession(sessionID).Actor(), garden.NoteKindNote, nil, true, sessionID); err != nil {
		d.logf("delegation exit not noted on %s: %v", seedID, err)
		return
	}
}

func (d *Daemon) delegateStoppedAt(agent string, sessionID protocol.SessionID) (question, screen string) {
	if session := d.store.Get(sessionID); session != nil {
		if peeked := d.agentPeekScreen(session); peeked != nil {
			screen = peeked.Text
		}
	}
	if reader, ok := harness.As[harness.FolderTrustReader](d.adapterOf(agent, d.kindOf(sessionID))); ok && reader.ShowsFolderTrustQuestion(screen) {
		question = fmt.Sprintf("%s is stopped at its folder-trust question and starts only after someone answers it in session %s", agent, shortSessionID(sessionID))
	}
	return question, screen
}

func (d *Daemon) noteDelegatedStallOnSeed(agent string, sessionID protocol.SessionID, unconfirmed string) string {
	stoppedAt, screen := d.delegateStoppedAt(agent, sessionID)
	var b strings.Builder
	if stoppedAt != "" {
		unconfirmed = stoppedAt + "; " + unconfirmed
		fmt.Fprintf(&b, "Nothing here is being worked on: %s.", stoppedAt)
	} else {
		fmt.Fprintf(&b, "The delegated agent (%s) reported no first turn within %s, so nothing here may be being worked on. Session: %s. `attn agent peek %s` shows its pane.", agent, delegationFirstTurnTimeout, sessionID, shortSessionID(sessionID))
	}
	if tail := seedNoteScreenTail(screen); tail != "" {
		b.WriteString("\n\nScreen now:\n\n")
		for _, line := range strings.Split(tail, "\n") {
			b.WriteString("    " + line + "\n")
		}
	}
	seedID, _ := d.gardenDispatchCrown(sessionID)
	if strings.TrimSpace(seedID) == "" {
		return unconfirmed
	}
	if _, err := d.appendSeedNote(seedID, strings.TrimRight(b.String(), "\n"), d.partyOfSession(sessionID).Actor(), garden.NoteKindNote, nil, true, sessionID); err != nil {
		d.logf("delegation stall not noted on %s: %v", seedID, err)
	}
	return unconfirmed
}

func seedNoteScreenTail(text string) string {
	text = strings.TrimRight(text, "\n")
	if len(text) > seedNoteScreenMaxBytes {
		text = "[first " + fmt.Sprint(len(text)-seedNoteScreenMaxBytes) + " bytes omitted]\n" + text[len(text)-seedNoteScreenMaxBytes:]
	}
	return text
}

func (d *Daemon) watchRecoveredLaunches() {
	records, err := d.store.PendingDelegationOperations()
	if err != nil {
		d.logf("load pending delegation launches: %v", err)
		return
	}
	for i := range records {
		sessionID := records[i].Operation.SessionID
		if d.store.Get(sessionID) == nil {
			continue
		}
		watch := d.watchLaunch(sessionID)
		d.home.launchWatchMu.Lock()
		if d.home.recoveredLaunches == nil {
			d.home.recoveredLaunches = make(map[protocol.SessionID]*launchWatch)
		}
		d.home.recoveredLaunches[sessionID] = watch
		d.home.launchWatchMu.Unlock()
	}
}

func (d *Daemon) takeRecoveredLaunch(sessionID protocol.SessionID) *launchWatch {
	d.home.launchWatchMu.Lock()
	defer d.home.launchWatchMu.Unlock()
	watch := d.home.recoveredLaunches[sessionID]
	delete(d.home.recoveredLaunches, sessionID)
	return watch
}

func (w *launchWatch) settled() bool {
	select {
	case <-w.done:
		return true
	default:
		return false
	}
}
