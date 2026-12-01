package daemon

import (
	"slices"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

func (d *Daemon) subscribeAskTerminalSettling() {
	d.askTerminalsUnsubscribe = d.eventBus.Subscribe(bus.Filter{FactAskClosed}, func(bus.Event) { d.kickAskTerminalSettling() })
}

func (d *Daemon) unsubscribeAskTerminalSettling() {
	if d.askTerminalsUnsubscribe != nil {
		d.askTerminalsUnsubscribe()
		d.askTerminalsUnsubscribe = nil
	}
}

func (d *Daemon) kickAskTerminalSettling() {
	if !d.askTerminalsUnsettled.CompareAndSwap(false, true) {
		return
	}
	d.life.Go("settleAskTerminals", func() {
		d.askTerminalsUnsettled.Store(false)
		crashpoint.At(pausepoint.AskTerminalsSettling)
		d.settleAskTerminals()
	})
}

func (d *Daemon) settleAskTerminals() {
	held, err := d.store.TerminalsOfClosedAsks()
	defer func() { pausepoint.Done(pausepoint.AskTerminalsSettled, err) }()
	if err != nil {
		d.logf("asks: listing the terminals of asks no longer open: %v", err)
		return
	}
	for _, binding := range held {
		if err := d.endHeldShell(binding, "ask "+binding.AskID+" that held its terminal is no longer open"); err != nil {
			d.logf("asks: closing shell %s, whose ask %s is no longer open: %v", binding.SessionID, binding.AskID, err)
		}
	}
}

func (d *Daemon) endHeldShell(binding store.TerminalBinding, reason string) error {
	if err := d.requireSessionHost(binding.SessionID); err != nil {
		return err
	}
	if !d.closeTerminal(binding.SessionID, binding.TerminalID) {
		return nil
	}
	closing, err := d.beginSessionClose(binding.SessionID, store.SessionClose{By: who.Attn(), Reason: reason}, nil)
	if err != nil {
		return err
	}
	d.finishSessionClose(binding.SessionID, closing)
	return nil
}

// abandonHeldShell ends a held shell that no later settle will reach. On a machine the home cannot reach, it closes
// the record alone, as removing that machine does, and the machine's next copy of the home prunes the runtime.
func (d *Daemon) abandonHeldShell(binding store.TerminalBinding, reason string) error {
	if d.unreachableSessionHost(binding.SessionID) == "" {
		return d.endHeldShell(binding, reason)
	}
	if !d.closeTerminal(binding.SessionID, binding.TerminalID) {
		return nil
	}
	_, err := d.closeSessionRecord(binding.SessionID, store.SessionClose{By: who.Attn(), Reason: reason})
	return err
}

// terminalHolder is what holds a terminal in place of a pane: an open ask, a failed check of a home move to the
// terminal's machine, or a chat sign-in on the terminal's machine.
type terminalHolder struct {
	ask        string
	moveCheck  string
	chatSignIn protocol.ChatSignInPlace
}

func (h terminalHolder) holds() bool {
	return h.ask != "" || h.moveCheck != "" || h.chatSignIn != (protocol.ChatSignInPlace{})
}

func (h terminalHolder) String() string {
	switch {
	case h.ask != "":
		return "in ask " + h.ask
	case h.moveCheck != "":
		return "held by the " + h.moveCheck + " check of a home move"
	default:
		return "held by the sign-in to " + h.chatSignIn.Provider + " of " + h.chatSignIn.Agent
	}
}

func (d *Daemon) heldInPlaceOfPanes(sessionID protocol.SessionID) bool {
	terminals := d.terminalsOf(sessionID)
	for _, t := range terminals {
		if !d.terminals().holder(t).holds() {
			return false
		}
	}
	return len(terminals) > 0
}

// settleMoveCheckTerminals ends the shells that a check of a move to machine holds once a check run of that machine
// finds the check passing or no longer applicable.
func (d *Daemon) settleMoveCheckTerminals(machine string, checks []protocol.HomeMoveCheck) {
	held, err := d.store.TerminalsOfMoveChecks(machine)
	if err != nil {
		d.logf("home move: listing the shells the checks of %s hold: %v", machine, err)
		return
	}
	for _, binding := range held {
		if slices.ContainsFunc(checks, func(c protocol.HomeMoveCheck) bool { return !c.Ok && c.Name == binding.MoveCheck }) {
			continue
		}
		reason := "the " + binding.MoveCheck + " check of a home move to " + machine + " that held its terminal no longer applies"
		if slices.ContainsFunc(checks, func(c protocol.HomeMoveCheck) bool { return c.Ok && c.Name == binding.MoveCheck }) {
			reason = "the " + binding.MoveCheck + " check of a home move to " + machine + " that held its terminal passed"
		}
		if err := d.endHeldShell(binding, reason); err != nil {
			d.markMoveCheckTerminalPending(binding.TerminalID, reason)
			d.logf("home move: closing shell %s, whose %s check settled: %v", binding.SessionID, binding.MoveCheck, err)
			continue
		}
		d.clearMoveCheckTerminalPending(binding.TerminalID)
	}
}

// endMoveCheckTerminals ends the shells that move checks hold on every machine as a move to machine starts, which
// leaves no other move pending.
func (d *Daemon) endMoveCheckTerminals(machine string) {
	held, err := d.store.TerminalsOfAllMoveChecks()
	if err != nil {
		d.logf("home move: listing the shells move checks hold: %v", err)
		return
	}
	for _, binding := range held {
		if err := d.abandonHeldShell(binding, "a home move to "+machine+" started, so no move is pending for the "+binding.MoveCheck+" check that held its terminal"); err != nil {
			d.logf("home move: closing shell %s, which the %s check held: %v", binding.SessionID, binding.MoveCheck, err)
			continue
		}
		d.clearMoveCheckTerminalPending(binding.TerminalID)
	}
}

func (d *Daemon) markMoveCheckTerminalPending(id protocol.TerminalID, reason string) {
	d.moveCheckTerminalsMu.Lock()
	defer d.moveCheckTerminalsMu.Unlock()
	if d.moveCheckTerminalsPending == nil {
		d.moveCheckTerminalsPending = map[protocol.TerminalID]string{}
	}
	d.moveCheckTerminalsPending[id] = reason
}

func (d *Daemon) clearMoveCheckTerminalPending(id protocol.TerminalID) {
	d.moveCheckTerminalsMu.Lock()
	defer d.moveCheckTerminalsMu.Unlock()
	delete(d.moveCheckTerminalsPending, id)
}

func (d *Daemon) settleStartupMoveCheckTerminals() {
	held, err := d.store.TerminalsOfAllMoveChecks()
	if err != nil {
		d.logf("home move: listing the shells move checks hold at start: %v", err)
		return
	}
	if len(held) == 0 {
		return
	}
	d.moveCheckTerminalsMu.Lock()
	if d.moveCheckTerminalsPending == nil {
		d.moveCheckTerminalsPending = map[protocol.TerminalID]string{}
	}
	for _, binding := range held {
		if _, exists := d.moveCheckTerminalsPending[binding.TerminalID]; !exists {
			d.moveCheckTerminalsPending[binding.TerminalID] = "the home daemon restarted, so no move check is pending for the " + binding.MoveCheck + " check that held its terminal"
		}
	}
	d.moveCheckTerminalsMu.Unlock()
	d.settlePendingMoveCheckTerminals()
}

func (d *Daemon) kickMoveCheckTerminalSettling() {
	if !d.moveCheckTerminalsUnsettled.CompareAndSwap(false, true) {
		return
	}
	d.life.Go("settleMoveCheckTerminals", func() {
		d.moveCheckTerminalsUnsettled.Store(false)
		d.settlePendingMoveCheckTerminals()
	})
}

func (d *Daemon) settlePendingMoveCheckTerminals() {
	d.moveCheckTerminalsMu.Lock()
	if len(d.moveCheckTerminalsPending) == 0 {
		d.moveCheckTerminalsMu.Unlock()
		return
	}
	pending := make(map[protocol.TerminalID]string, len(d.moveCheckTerminalsPending))
	for id, reason := range d.moveCheckTerminalsPending {
		pending[id] = reason
	}
	d.moveCheckTerminalsMu.Unlock()

	held, err := d.store.TerminalsOfAllMoveChecks()
	if err != nil {
		d.logf("home move: listing the shells move checks hold to settle: %v", err)
		return
	}
	live := make(map[protocol.TerminalID]struct{}, len(held))
	for _, binding := range held {
		live[binding.TerminalID] = struct{}{}
	}
	d.moveCheckTerminalsMu.Lock()
	for id := range pending {
		if _, ok := live[id]; !ok {
			delete(d.moveCheckTerminalsPending, id)
		}
	}
	d.moveCheckTerminalsMu.Unlock()

	for _, binding := range held {
		reason, ok := pending[binding.TerminalID]
		if !ok {
			continue
		}
		if err := d.endHeldShell(binding, reason); err != nil {
			d.logf("home move: closing shell %s, which the %s check held: %v", binding.SessionID, binding.MoveCheck, err)
			continue
		}
		d.clearMoveCheckTerminalPending(binding.TerminalID)
	}
}
