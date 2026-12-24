package daemon

import (
	"context"
	"net/http"
	"sync"
	"sync/atomic"
	"time"

	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
	"github.com/victorarias/brout/gateway"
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
	mu         sync.Mutex
	transMu    sync.Mutex
	activateMu sync.Mutex
	state      homeState
	ctx        context.Context
	cancel     context.CancelFunc
	lift       func()
	activeCh   chan struct{}

	outposts               outpostsRuntime
	phones                 phonesRuntime
	senders                senderPairings
	homeGateway            homeGatewayConns
	homeGatewayUnsubscribe func()
	analyticsUpload        analyticsUpload
	brout                  *gateway.Gateway
	broutServer            http.Handler
	broutLoad              broutLoad

	gardenSeeds                    store.DocumentsMemo[gardenSeeds]
	gardenBeds                     store.DocumentsMemo[gardenBeds]
	gardenBedsMu                   sync.Mutex
	seedFileMu                     sync.Mutex
	gardenMintNoteID               func() (string, error)
	checkIDsMu                     sync.Mutex
	gardenWatchMu                  sync.Mutex
	gardenBellsResolvedThrough     int64
	dispatchSeedsMu                sync.Mutex
	dispatchSeeds                  map[protocol.SessionID]string
	dispatchersBySession           map[protocol.SessionID]who.Actor
	dispatchFromChief              map[protocol.SessionID]bool
	dispatchProjectionRevs         map[protocol.SessionID]int64
	dispatchSeedsLoaded            bool
	gardenSeedEventConsumerErr     error
	gardenSeedEventConsumerStarted bool
	seedBodyCoalesce               seedBodyCoalescer
	beforeSeedMoveWrite            func(seedID string)
	harvestWhenMu                  sync.Mutex
	harvestWhenUntracked           map[string]bool
	tenderResumes                  tenderResumeLedger

	gitHubHostsKnown       chan struct{}
	gitHubPollingOffLogged bool
	prRefreshMu            sync.Mutex
	launchFetch            launchFetch
	prDetailFetches        prDetailFetches
	sessionPRUnsubHooks    func()
	sessionPRHosts         func(host string) (sessionPRHost, bool)
	sessionPRRefreshMu     sync.Mutex
	sessionPRNotFoundSince map[string]time.Time
	sessionPRFailingSince  map[string]time.Time

	automationMu            sync.Mutex
	automationLaunchResults sync.Map
	automationLaunchWaits   sync.Map

	delegationMu                sync.Mutex
	delegationRunning           map[string]bool
	routingMu                   sync.Mutex
	routingPicks                map[string]int
	delegationCheckoutMu        sync.Mutex
	delegationWaitsForFirstTurn bool

	inboxMu          sync.Mutex
	mailboxWakes     map[who.Address]*mailboxWake
	doorbells        map[protocol.SessionID]*doorbell
	inboxUnsubscribe func()

	crewCharterMu      sync.Mutex
	crewStartMu        sync.Mutex
	crewExitedMu       sync.Mutex
	crewExitedSessions map[string]string

	emptyDesktops       emptyDesktopRemoval
	modules             *modules.Store
	moduleData          moduleData
	surfaces            sessionSurfaces
	programsOnce        sync.Once
	programs            *modulePrograms
	desktopTiles        desktopTileDelivery
	moduleScreenReports moduleScreenReports
	moduleFolders       moduleFolders
	tileWaits           tileWaits

	attachmentMu                sync.Mutex
	phonePictureMu              sync.Mutex
	askTerminalsUnsubscribe     func()
	askedSurfacesUnsubscribe    func()
	askTerminalsUnsettled       atomic.Bool
	moveCheckTerminalsMu        sync.Mutex
	moveCheckTerminalsPending   map[protocol.TerminalID]string
	moveCheckTerminalsUnsettled atomic.Bool
	botTurnsUnsubscribe         func()
	fileCopiesUnsubscribe       func()
	routineRunsUnsubscribe      func()
	routineHandoffs             routineHandoffs
	attention                   attentionCheckpoints
	lastBackupMu                sync.Mutex
	lastBackupAt                time.Time
	homeMove                    homeMoveRuntime
	homePathsPush               homePathsPush
	conversationKeepMu          sync.Mutex
	launchWatchMu               sync.Mutex
	launchWatches               map[protocol.SessionID]*launchWatch
	recoveredLaunches           map[protocol.SessionID]*launchWatch
	forkOffers                  forkOffers
	sessionActivityRunsMu       sync.Mutex
	sessionActivityRuns         map[protocol.SessionID]sessionActivityRun
	costWindows                 sessionCostWindows
}

func newHome(modulesDir string) *Home {
	h := &Home{
		gitHubHostsKnown:            make(chan struct{}),
		desktopTiles:                newDesktopTileDelivery(),
		delegationWaitsForFirstTurn: true,
		moduleFolders:               newModuleFolders(),
	}
	if modulesDir != "" {
		h.modules = modules.NewStore(modulesDir)
	}
	return h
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

func (h *Home) Refusal(notHome string) string {
	h.mu.Lock()
	defer h.mu.Unlock()
	switch h.state {
	case homeActive:
		return ""
	case homeHeld:
		return homeHeldReason
	case homeYielded:
		return homeYieldedReason
	default:
		return notHome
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

func (h *Home) DeriveContext(parent context.Context) (context.Context, context.CancelFunc, bool) {
	homeCtx, ok := h.Context()
	if !ok {
		return inactiveHomeContext(), func() {}, false
	}
	ctx, cancel := context.WithCancel(parent)
	stop := context.AfterFunc(homeCtx, cancel)
	return ctx, func() {
		stop()
		cancel()
	}, true
}

func (h *Home) Spawn(d *Daemon, name string, fn func(context.Context)) bool {
	homeCtx, ok := h.Context()
	if !ok {
		return false
	}
	return d.life.Go(name, func() { fn(homeCtx) })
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
		h.lift = s.Home().Fence()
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

	h.analyticsUpload.withdraw()
	d.configurePhoneAccess()
	d.reloadBrout()
	d.configureNotebookSync()
	d.stopModules()
	d.pauseInbox()
	d.pauseAttentionCheckpoints()
	d.stopEmptyDesktopRemoval()
	began := time.Now()
	_ = d.worktreeMaintenance.ProtectFromAutomaticCleanup(d.life.Context(), func(foregroundCleanupProtection) error {
		d.settleJobQueueRole()
		return nil
	})
	d.logf("home move %s: home jobs ended after %s", id, time.Since(began).Round(time.Millisecond))
	d.keepConversations(d.clock.Wall())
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
	if h.lift != nil {
		h.lift()
		h.lift = nil
	}
	var resumedCtx context.Context
	if isHome && !d.life.Ended() {
		h.activateLocked(d.life.Context())
		resumedCtx = h.ctx
	} else {
		h.cancelLocked()
		h.state = homeOff
	}
	h.mu.Unlock()
	d.reconcileHomeSubsystems(homeReconcile{configureBrout: true, configureNotebookSync: true})
	if resumedCtx != nil {
		d.prepareHomeStore(resumedCtx)
		h.Spawn(d, "resumeHomeAfterHold", d.activateHomeSubsystems)
	}
}

func (d *Daemon) prepareHomeStore(homeCtx context.Context) {
	d.home.activateMu.Lock()
	defer d.home.activateMu.Unlock()
	if homeCtx.Err() != nil || d.store == nil {
		return
	}
	d.homeDesktopsListingChanged()
	if homeCtx.Err() != nil {
		return
	}
	d.ensureGardenCollections()
	if homeCtx.Err() != nil {
		return
	}
	d.ensureCrewCollections()
	if homeCtx.Err() != nil {
		return
	}
	d.importCrewHomes()
	if homeCtx.Err() != nil {
		return
	}
	d.ensureChiefs()
	if homeCtx.Err() != nil {
		return
	}
	d.removeEmptyDesktops()
}

func (d *Daemon) activateHomeSubsystems(homeCtx context.Context) {
	select {
	case <-d.recoverySettledSignal():
	case <-homeCtx.Done():
		return
	}
	d.home.activateMu.Lock()
	defer d.home.activateMu.Unlock()
	if homeCtx.Err() != nil || d.store == nil {
		return
	}
	d.setUpModules()
	if homeCtx.Err() != nil {
		return
	}
	d.recoverChatHarnesses(homeCtx)
	if homeCtx.Err() != nil {
		return
	}
	d.settleAskTerminals()
	if homeCtx.Err() != nil {
		return
	}
	d.settleStartupMoveCheckTerminals()
	if homeCtx.Err() != nil {
		return
	}
	d.resumeLaunches()
	if homeCtx.Err() != nil {
		return
	}
	d.resumePendingDelegations()
	if homeCtx.Err() != nil {
		return
	}
	if !d.recoverAutomationsAtStart(homeCtx) || homeCtx.Err() != nil {
		return
	}
	d.life.Go("settleAllRoutines", d.settleAllRoutines)
	d.life.Go("keepMissingAskFiles", func() { d.keepMissingAskFiles(homeCtx, "") })
	d.recoverInbox()
	if homeCtx.Err() != nil {
		return
	}
	d.reviveRecoverableAgents(homeCtx, "")
	if homeCtx.Err() != nil {
		return
	}
	d.startAttentionCheckpoints(homeCtx)
}

func (h *Home) ApplyEnrollment(d *Daemon, opts homeReconcile) {
	h.transMu.Lock()
	defer h.transMu.Unlock()
	isHome := d.enrollmentStatus().IsHome()
	h.mu.Lock()
	wasHome := h.state != homeOff
	var promotedCtx context.Context
	if !isHome || d.life.Ended() {
		h.cancelLocked()
		if h.lift != nil {
			h.lift()
			h.lift = nil
		}
		h.state = homeOff
	} else if h.state == homeOff {
		h.activateLocked(d.life.Context())
		promotedCtx = h.ctx
	}
	h.mu.Unlock()
	if !isHome {
		h.analyticsUpload.withdraw()
		d.stopModules()
		d.pauseInbox()
		d.pauseAttentionCheckpoints()
		d.stopEmptyDesktopRemoval()
		h.resetTransient()
	}
	if err := d.fileCache.BelongTo(d.enrollmentStatus().CopiedFrom()); err != nil {
		d.logf("file cache: clearing the files of another home: %v", err)
	}
	if wasHome != isHome {
		opts.reconfigureOutposts = true
	}
	d.reconcileHomeSubsystems(opts)
	if promotedCtx != nil {
		d.prepareHomeStore(promotedCtx)
		h.Spawn(d, "activateHomeAfterPromotion", d.activateHomeSubsystems)
	}
}

func (h *Home) Stop() {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.cancelLocked()
	h.state = homeOff
}

func (h *Home) resetTransient() {
	h.dispatchSeedsMu.Lock()
	h.dispatchSeedsLoaded = false
	h.dispatchSeeds = nil
	h.dispatchersBySession = nil
	h.dispatchFromChief = nil
	h.dispatchProjectionRevs = nil
	h.dispatchSeedsMu.Unlock()

	h.launchFetch.mu.Lock()
	h.launchFetch.finishedAt = time.Time{}
	h.launchFetch.mu.Unlock()

	h.harvestWhenMu.Lock()
	h.harvestWhenUntracked = nil
	h.harvestWhenMu.Unlock()

	h.sessionPRRefreshMu.Lock()
	h.sessionPRNotFoundSince = nil
	h.sessionPRFailingSince = nil
	h.sessionPRRefreshMu.Unlock()

	h.moduleData.mu.Lock()
	h.moduleData.trees = nil
	h.moduleData.mu.Unlock()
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
	if d.home.Active() {
		for _, host := range d.gitHubHosts() {
			d.store.Home().RememberGitHubHost(host)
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
