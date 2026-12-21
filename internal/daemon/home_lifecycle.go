package daemon

import (
	"context"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/store"
)

type homeState int

const (
	homeOff homeState = iota
	homeActive
	homeHeld
	homeYielded
)

const (
	homeHeldReason    = "this home is moving to another machine and holds everything until the move ends"
	homeYieldedReason = "this home rolled a move back and waits until the machine it moved to is its outpost again; roll the move back again to stop waiting"
)

var (
	inactiveHomeOnce sync.Once
	inactiveHomeCtx  context.Context
)

func inactiveHomeContext() context.Context {
	inactiveHomeOnce.Do(func() {
		ctx, cancel := context.WithCancel(context.Background())
		cancel()
		inactiveHomeCtx = ctx
	})
	return inactiveHomeCtx
}

type homeReconcile struct {
	configureBrout        bool
	configureNotebookSync bool
	reconfigureOutposts   bool
}

type Home struct {
	mu       sync.Mutex
	transMu  sync.Mutex
	state    homeState
	ctx      context.Context
	cancel   context.CancelFunc
	lift     func()
	activeCh chan struct{}
}

func (h *Home) WaitActive(ctx context.Context) bool {
	for {
		h.mu.Lock()
		if h.state == homeActive {
			h.mu.Unlock()
			return true
		}
		if h.activeCh == nil {
			h.activeCh = make(chan struct{})
		}
		ch := h.activeCh
		h.mu.Unlock()
		select {
		case <-ch:
		case <-ctx.Done():
			return false
		}
	}
}

func (h *Home) Active() bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.state == homeActive
}

func (h *Home) Held() bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.state == homeHeld
}

func (h *Home) Yielded() bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.state == homeYielded
}

func (h *Home) IdleReason() string {
	h.mu.Lock()
	defer h.mu.Unlock()
	switch h.state {
	case homeHeld:
		return homeHeldReason
	case homeYielded:
		return homeYieldedReason
	default:
		return ""
	}
}

func (h *Home) Context() (context.Context, bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.state == homeActive && h.ctx != nil {
		return h.ctx, true
	}
	return inactiveHomeContext(), false
}

func (h *Home) StartHeld() {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.cancelLocked()
	h.state = homeHeld
}

func (h *Home) StartYielded() {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.cancelLocked()
	h.state = homeYielded
}

func (h *Home) Start(d *Daemon) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if !d.enrollmentStatus().IsHome() || d.life.Ended() {
		h.cancelLocked()
		h.state = homeOff
		return
	}
	if h.state == homeHeld || h.state == homeYielded {
		h.cancelLocked()
		return
	}
	h.activateLocked(d.life.Context())
}

func (h *Home) Fence(s *store.Store) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if (h.state == homeHeld || h.state == homeYielded) && h.lift == nil {
		h.lift = s.Fence()
	}
}

func (h *Home) Hold(d *Daemon, id string) {
	h.transMu.Lock()
	defer h.transMu.Unlock()
	h.mu.Lock()
	if h.state == homeHeld {
		h.mu.Unlock()
		return
	}
	h.cancelLocked()
	h.state = homeHeld
	h.mu.Unlock()

	d.analyticsUpload.withdraw()
	d.configurePhoneAccess()
	d.reloadBrout()
	d.configureNotebookSync()
	d.stopEveryModuleProgram()
	began := time.Now()
	_ = d.worktreeMaintenance.ProtectFromAutomaticCleanup(d.life.Context(), func(foregroundCleanupProtection) error {
		d.settleJobQueueRole()
		return nil
	})
	d.logf("home move %s: home jobs ended after %s", id, time.Since(began).Round(time.Millisecond))
	d.keepConversations(time.Now())
	h.Fence(d.store)
}

func (h *Home) Resume(d *Daemon) {
	h.transMu.Lock()
	defer h.transMu.Unlock()
	isHome := d.enrollmentStatus().IsHome()
	h.mu.Lock()
	if h.state != homeHeld && h.state != homeYielded {
		h.mu.Unlock()
		return
	}
	lift := h.lift
	h.lift = nil
	h.mu.Unlock()
	if lift != nil {
		lift()
	}
	h.mu.Lock()
	if isHome && !d.life.Ended() {
		h.activateLocked(d.life.Context())
	} else {
		h.cancelLocked()
		h.state = homeOff
	}
	h.mu.Unlock()
	d.reconcileHomeSubsystems(homeReconcile{configureBrout: true, configureNotebookSync: true})
	if d.runsHomeRole() {
		d.life.Go("resumeHomeAfterHold", func() {
			select {
			case <-d.recoverySettledSignal():
			case <-d.life.Done():
				return
			}
			if !d.runsHomeRole() {
				return
			}
			d.startModulePrograms()
			d.recoverChatHarnesses(d.life.Context())
			d.settleAskTerminals()
			d.settleStartupMoveCheckTerminals()
			d.resumeLaunches()
			d.recoverInbox()
			d.reviveRecoverableAgents("")
		})
	}
}

func (h *Home) ApplyEnrollment(d *Daemon, opts homeReconcile) {
	h.transMu.Lock()
	defer h.transMu.Unlock()
	isHome := d.enrollmentStatus().IsHome()
	h.mu.Lock()
	wasHome := h.state != homeOff
	var lift func()
	if !isHome || d.life.Ended() {
		h.cancelLocked()
		lift, h.lift = h.lift, nil
		h.state = homeOff
	} else if h.state == homeOff {
		h.activateLocked(d.life.Context())
	}
	h.mu.Unlock()
	if lift != nil {
		lift()
	}
	if !isHome {
		d.analyticsUpload.withdraw()
		d.stopEveryModuleProgram()
	}
	if wasHome != isHome {
		opts.reconfigureOutposts = true
	}
	d.reconcileHomeSubsystems(opts)
}

func (h *Home) Stop() {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.cancelLocked()
	h.state = homeOff
}

func (h *Home) activateLocked(parent context.Context) {
	if h.state == homeActive && h.ctx != nil && h.ctx.Err() == nil {
		return
	}
	h.cancelLocked()
	h.ctx, h.cancel = context.WithCancel(parent)
	h.state = homeActive
	if h.activeCh != nil {
		close(h.activeCh)
		h.activeCh = nil
	}
}

func (h *Home) cancelLocked() {
	if h.cancel != nil {
		h.cancel()
		h.cancel = nil
	}
	h.ctx = nil
}

func (d *Daemon) reconcileHomeSubsystems(opts homeReconcile) {
	if d.runsHomeRole() {
		for _, host := range d.gitHubHosts() {
			d.store.RememberGitHubHost(host)
		}
	}
	if opts.reconfigureOutposts {
		d.configureOutposts()
	}
	d.configureAnalytics()
	d.configurePhoneAccess()
	if opts.configureBrout {
		d.reloadBrout()
	}
	d.refreshJobQueueRole()
	if opts.configureNotebookSync {
		d.configureNotebookSync()
	}
}
