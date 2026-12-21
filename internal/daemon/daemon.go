package daemon

import (
	"bufio"
	"bytes"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon/internal/checkout"

	"golang.org/x/sync/singleflight"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/classifier"
	"github.com/victorarias/attn/internal/codenav"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/diag"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/faultpoint"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/github"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtin"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/logging"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/pathutil"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/unixsock"
	"github.com/victorarias/attn/internal/who"
	"github.com/victorarias/brout/gateway"
)

type workerReconcileReport struct {
	Created           int
	StateUpdated      int
	MarkedIdle        int
	MarkedRecoverable int
	Reaped            int
	SkippedIdle       int
	SkippedRecent     int
	SkippedShell      int
	LikelyAlive       int
	LivenessUnknown   int
	MissingMetadata   int
	Changed           bool
	ChangedSessionIDs []string
}

func (r *workerReconcileReport) markChanged(sessionID protocol.SessionID) {
	r.Changed = true
	r.ChangedSessionIDs = append(r.ChangedSessionIDs, string(sessionID))
}

const (
	branchMonitorInterval = 15 * time.Second

	backupInterval = 6 * time.Hour
	backupKeep     = 12

	startupRecoveryRetryMax       = 2
	startupRecoveryRetryDelay     = 500 * time.Millisecond
	deferredRecoveryMaxAttempts   = 3
	deferredRecoveryRetryInterval = 10 * time.Second
	deferredRecoveryRPCTimeout    = 5 * time.Second
	sharedHostProbeTimeout        = 20 * time.Second

	warnWorkerRecoveryPartial     = "worker_recovery_partial"
	warnStaleSessionsPruned       = "stale_sessions_pruned"
	warnStaleSessionMissingWorker = "stale_session_missing_worker"
	warnGHNotInstalled            = "gh_not_installed"
	warnGHVersionTooOld           = "gh_version_too_old"
)

var ErrAlreadyRunning = errors.New("daemon already running")

const (
	PIDLockReleaseTimer stepclock.Name = "pid-lock-release"
	// A gone daemon's child keeps the lock only until its exec closes the inherited descriptor:
	// at most 38ms over 16 such holds, on 4 CPUs shared with 12 busy loops (2026-11-05).
	PIDLockReleaseTripwire = 5 * time.Second
)

type Daemon struct {
	monitorsOnce            sync.Once
	monitorState            *monitorIndex
	outposts                outpostsRuntime
	releases                releaseAvailability
	homeUpdate              homeUpdateNotice
	updateRuns              updateRuns
	outpost                 outpostRuntime
	homeGateway             homeGatewayConns
	phones                  phonesRuntime
	senders                 senderPairings
	recentFileStat          func(string) (os.FileInfo, error)
	recentFilePruneGate     chan struct{}
	socketPath              string
	pidPath                 string
	run                     daemonRun
	pidFile                 *os.File
	dataRoot                string
	daemonInstanceID        string
	clientToken             string
	agentKey                agentKey
	agentToolSet            agentToolServers
	store                   *store.Store
	gardenSeeds             store.DocumentsMemo[gardenSeeds]
	gardenBeds              store.DocumentsMemo[gardenBeds]
	gardenBedsMu            sync.Mutex
	prRefreshMu             sync.Mutex
	launchFetch             launchFetch
	prDetailFetches         prDetailFetches
	automationMu            sync.Mutex
	automationLaunchResults sync.Map
	automationLaunchWaits   sync.Map
	repositoryStores        repositoryStores
	wsWriteTimeout          time.Duration
	wsPingInterval          time.Duration
	wsPingTimeout           time.Duration
	listener                net.Listener
	httpServer              *http.Server
	httpListener            net.Listener
	httpHandler             http.Handler
	diagServer              *diag.Server
	diagListener            net.Listener
	harnessWSListenerFD     string
	harnessDiagListenerFD   string
	startedByHomeUnit       bool
	wsHub                   *wsHub
	startedAt               time.Time
	analyticsUpload         analyticsUpload
	analyticsOnSince        atomic.Pointer[time.Time]
	appIdentity             atomic.Pointer[appIdentity]
	departedPresentUntil    time.Time
	presenceMu              sync.RWMutex
	crewCharterMu           sync.Mutex
	life                    lifetime
	stopOnce                sync.Once
	logger                  *logging.Logger
	debugLogging            bool
	ghRegistry              *github.ClientRegistry
	repositoryIndex         git.CloneIndex
	repositoryScanMu        sync.Mutex
	scanningRepositories    *sharedCalls[string, protocol.RepositoryScan]
	lastScans               map[string]protocol.MachineClones
	reopenGitMu             sync.Mutex
	sessionDirectories      sessionDirectories
	checkoutCoord           checkoutCoordinator
	returningWorktrees      *sharedCalls[protocol.SessionID, protocol.ReopenWorktreeResult]
	reopenBranches          *sharedCalls[reopenBranchKey, branchInspection]
	gitExec                 gitExecutor
	worktreeMaintenance     worktreeMaintenanceCoordinator
	worktreeCreators        worktreeCreators
	warnings                []protocol.DaemonWarning
	warningsMu              sync.RWMutex
	ptyBackend              ptybackend.Backend
	sharedPTYHost           *ptybackend.WorkerBackend
	harnessHostBinary       string
	chatAgents              chatAgents
	upgradingMu             sync.Mutex
	upgradingWorkers        map[harness.TerminalID]chan struct{}
	ptyRecovered            chan struct{}
	monitorTerminalsDirty   atomic.Bool

	sessionTitleExec func(ctx context.Context, session *protocol.Session, conversation string) (string, error)

	seedFileMu                  sync.Mutex
	harnessModelQueries         singleflight.Group
	harnessModelCatalogs        sync.Map
	delegationMu                sync.Mutex
	delegationRunning           map[string]bool
	routingMu                   sync.Mutex
	routingPicks                map[string]int
	delegationCheckoutMu        sync.Mutex
	delegationWaitsForFirstTurn bool
	launchWatchMu               sync.Mutex
	launchWatches               map[protocol.SessionID]*launchWatch
	recoveredLaunches           map[protocol.SessionID]*launchWatch
	typedCommands               sync.Map
	terminalExitIntentMu        sync.Mutex
	terminalExitIntents         map[harness.TerminalID]terminalExitIntent
	replacedRuntimes            map[harness.TerminalID][]string

	sessionLifecycles  sessionLifecycleCoordinator
	pendingAdoptionsMu sync.Mutex
	pendingAdoptions   map[pendingAdoptionKey]harness.Adoption
	terminalEndLocks   sessionLocks

	terminalsOnce               sync.Once
	ptySizes                    terminalSizes
	routerOnce                  sync.Once
	commandsOnce                sync.Once
	commands                    *command.Layer
	routes                      *Router
	terminalState               *terminalRegistry
	listenAgentSocket           func(path string) (net.Listener, error)
	tenderResumes               tenderResumeLedger
	compactions                 compactionLedger
	attention                   attentionCheckpoints
	brout                       *gateway.Gateway
	broutServer                 http.Handler
	broutLoad                   broutLoad
	broutEndpoint               broutEndpoint
	homeReports                 homeReportQueue
	returned                    returnedInputs
	clientCommands              map[string]registeredClientCommand
	socketCommands              map[string]func(ctx context.Context, msg any) protocol.Response
	catalogCommands             map[string]command.Handler
	profileSnapshots            []harness.ProfileSnapshot
	couriers                    *courier.Couriers
	builtins                    []harness.Harness
	pluginHarnesses             builtin.PluginHarnesses
	attachmentMu                sync.Mutex
	inboxMu                     sync.Mutex
	mailboxWakes                map[who.Address]*mailboxWake
	doorbells                   map[protocol.SessionID]*doorbell
	inboxUnsubscribe            func()
	monitorPolicyUnsubscribe    func()
	botTurnsUnsubscribe         func()
	chatConfigUnsubscribe       func()
	askTerminalsUnsubscribe     func()
	dataSetsUnsubscribe         func()
	askTerminalsUnsettled       atomic.Bool
	moveCheckTerminalsMu        sync.Mutex
	moveCheckTerminalsPending   map[protocol.TerminalID]string
	moveCheckTerminalsUnsettled atomic.Bool
	crewStartMu                 sync.Mutex
	crewExitedMu                sync.Mutex
	crewExitedSessions          map[string]string
	supportInputTraceOnce       sync.Once
	supportInputTrace           *supportInputTraceRing

	emptyDesktops emptyDesktopRemoval

	modelCallsRunning modelCallsRunning
	modelCallSpare    modelCallSpare

	recoveryMu          sync.RWMutex
	recovering          bool
	recoverySettled     chan struct{}
	notebookSync        notebookSyncRuntime
	notebookSyncWatch   bool
	notebookMu          sync.Mutex
	notebookStores      map[string]*notebook.Store
	rootWatcherMu       sync.Mutex
	fsWatch             func(*stepclock.Clock, string, string, func([]string)) (*notebook.Watcher, error)
	folderWatch         func(*stepclock.Clock, string, func(), func(error)) *notebook.FolderWatcher
	clock               *stepclock.Clock
	vitals              *machinevitals.Sampler
	modules             *modules.Store
	moduleData          moduleData
	surfaces            sessionSurfaces
	programsOnce        sync.Once
	programs            *modulePrograms
	processes           *machinevitals.Processes
	rootWatchers        map[fsWatchKey]*notebook.Watcher
	fsMu                sync.Mutex
	fsStores            map[string]*fsdoc.Store
	fsWatchMu           sync.Mutex
	fsWatchRefs         map[fsWatchKey]map[*wsClient]int
	pendingInitialWS    map[*wsClient]struct{}
	gitHubHostsKnown    chan struct{}
	startedOnce         sync.Once
	startedCh           chan struct{}
	plugins             *pluginRegistry
	declarativePlugins  declarativePluginState
	pluginSupervisorMu  sync.Mutex
	pluginSupervisor    *pluginSupervisor
	pluginHealthEnabled bool

	pluginDir      string
	busPinMu       sync.Mutex
	busPinEpisodes map[string]*busPinEpisode
	busPinAge      time.Duration
	removePlugin   func(pluginDir, name string) error
	pluginActionMu sync.Mutex

	loginEnv         *loginEnv
	pluginStartEnded chan struct{}

	terminalThemeMu sync.Mutex
	terminalTheme   pty.TerminalTheme

	openTileMu sync.Mutex

	desktopTiles     desktopTileDelivery
	scriptReports    scriptReports
	keptViewFolders  keptViewFolders
	viewFollows      viewFollows
	shipping         sync.Mutex
	viewStoreSchemas viewStoreSchemaCache
	tileDocuments    tileDocumentWatch
	viewRuns         viewRuns
	dataSets         dataSets
	costWindows      sessionCostWindows
	codeNav          *codenav.Manager
	codeNavOutside   codeNavOutside
	codeNavSetups    codeNavSetups

	browserControl         appRequests[browserControlResult]
	calloutRequests        appRequests[calloutReply]
	appPerformanceRequests appRequests[*protocol.AppPerformance]
	viewTileRequests       appRequests[viewTileReply]

	lastBackupMu sync.Mutex
	lastBackupAt time.Time

	gardenMintNoteID           func() (string, error)
	gardenNow                  func() time.Time
	gitHubPollingOffLogged     bool
	checkIDsMu                 sync.Mutex
	gardenWatchMu              sync.Mutex
	gardenBellsResolvedThrough int64
	dispatchSeedsMu            sync.Mutex
	dispatchSeeds              map[protocol.SessionID]string
	dispatchersBySession       map[protocol.SessionID]who.Actor
	dispatchFromChief          map[protocol.SessionID]bool
	dispatchProjectionRevs     map[protocol.SessionID]int64
	dispatchSeedsLoaded        bool

	eventBus                       *bus.Bus
	busUnsubscribe                 func()
	homeGatewayUnsubscribe         func()
	gardenSeedEventConsumerErr     error
	gardenSeedEventConsumerStarted bool

	liveDocs         liveDocs
	blockDocs        blockDocs
	seedBodyCoalesce seedBodyCoalescer

	docSubsMu              sync.Mutex
	docSubs                map[string]*docSubscription
	docSubsSeq             int64
	docUnsubHooks          func()
	sessionPRUnsubHooks    func()
	sessionPRHosts         func(host string) (sessionPRHost, bool)
	sessionPRRefreshMu     sync.Mutex
	sessionPRNotFoundSince map[string]time.Time
	sessionPRFailingSince  map[string]time.Time
	beforeSeedMoveWrite    func(seedID string)

	harvestWhenMu        sync.Mutex
	harvestWhenUntracked map[string]bool

	snapshotMu           sync.Mutex
	snapshotDepth        int
	pendingSnapshots     map[string]func()
	pendingSnapshotOrder []string

	conversationKeepMu   sync.Mutex
	jobQueueMu           sync.RWMutex
	jobQueue             *jobs.Runner
	jobQueueRoleChanged  chan chan struct{}
	home                 Home
	homeMove             homeMoveRuntime
	homePathsPush        homePathsPush
	harnessCrons         []harnessCron
	taskFailureRenderers map[string]taskFailureRenderer

	forkOffers            forkOffers
	sessionActivityRunsMu sync.Mutex
	sessionActivityRuns   map[protocol.SessionID]sessionActivityRun
}

func (d *Daemon) addWarning(code, message string) {
	d.warningsMu.Lock()
	defer d.warningsMu.Unlock()
	for _, w := range d.warnings {
		if w.Code == code && w.Message == message {
			return
		}
	}
	d.warnings = append(d.warnings, protocol.DaemonWarning{
		Code:    code,
		Message: message,
	})
}

func (d *Daemon) getWarnings() []protocol.DaemonWarning {
	d.warningsMu.RLock()
	defer d.warningsMu.RUnlock()
	if len(d.warnings) == 0 {
		return nil
	}
	result := make([]protocol.DaemonWarning, len(d.warnings))
	copy(result, d.warnings)
	return result
}

func (d *Daemon) clearWarnings() {
	d.warningsMu.Lock()
	defer d.warningsMu.Unlock()
	d.warnings = nil
}

func (d *Daemon) setRecovering(value bool) {
	var pending []*wsClient

	d.recoveryMu.Lock()
	if value && !d.recovering {
		d.recoverySettled = make(chan struct{})
	}
	if !value && d.recovering && d.recoverySettled != nil {
		close(d.recoverySettled)
	}
	d.recovering = value
	if !value {
		pending = make([]*wsClient, 0, len(d.pendingInitialWS))
		for client := range d.pendingInitialWS {
			pending = append(pending, client)
		}
		d.pendingInitialWS = make(map[*wsClient]struct{})
	}
	d.recoveryMu.Unlock()

	if !value {
		for _, client := range pending {
			d.sendInitialState(client, nil)
		}
	}
}

func (d *Daemon) isRecovering() bool {
	d.recoveryMu.RLock()
	defer d.recoveryMu.RUnlock()
	return d.recovering
}

var recoveryAlreadySettled = func() <-chan struct{} {
	settled := make(chan struct{})
	close(settled)
	return settled
}()

func (d *Daemon) recoverySettledSignal() <-chan struct{} {
	d.recoveryMu.RLock()
	defer d.recoveryMu.RUnlock()
	if !d.recovering || d.recoverySettled == nil {
		return recoveryAlreadySettled
	}
	return d.recoverySettled
}

func (d *Daemon) scheduleInitialState(client *wsClient, stages *commandStages) {
	sendNow := false

	d.recoveryMu.Lock()
	if d.recovering {
		d.pendingInitialWS[client] = struct{}{}
	} else {
		sendNow = true
	}
	d.recoveryMu.Unlock()

	if sendNow {
		stages.finish("admit_client")
		d.sendInitialState(client, stages)
	}
}

func (d *Daemon) dropPendingInitialState(client *wsClient) {
	d.recoveryMu.Lock()
	defer d.recoveryMu.Unlock()
	delete(d.pendingInitialWS, client)
}

func (d *Daemon) currentTerminalTheme() pty.TerminalTheme {
	d.terminalThemeMu.Lock()
	theme := d.terminalTheme
	d.terminalThemeMu.Unlock()
	return theme
}

func (d *Daemon) setCurrentTerminalTheme(theme pty.TerminalTheme) {
	d.terminalThemeMu.Lock()
	d.terminalTheme = theme
	d.terminalThemeMu.Unlock()
}

func (d *Daemon) StartedByHomeUnit() { d.startedByHomeUnit = true }

func (d *Daemon) RecoverGUIPath() {
	if err := pathutil.EnsureGUIPath(); err != nil {
		d.logf("PATH recovery failed: %v", err)
	}
}

func (d *Daemon) RemoveLegacyStateFile() {
	legacyPath := config.StatePath()
	if os.Remove(legacyPath) == nil {
		d.logf("Removed legacy state file: %s", legacyPath)
	}
}

func (d *Daemon) signalStarted() {
	d.startedOnce.Do(func() {
		if d.startedCh == nil {
			d.startedCh = make(chan struct{})
		}
		close(d.startedCh)
	})
}

func (d *Daemon) Started() <-chan struct{} {
	return d.startedCh
}

func New(socketPath string) *Daemon {
	logger, _ := logging.New(logging.DefaultLogPath())

	classifier.SetLogger(func(format string, args ...interface{}) {
		logger.Infof(format, args...)
	})
	git.SetLogFunc(func(format string, args ...interface{}) {
		logger.Infof(format, args...)
	})

	dataRoot := filepath.Dir(socketPath)
	pidPath := filepath.Join(dataRoot, "attn.pid")

	d := &Daemon{
		recentFileStat:      os.Stat,
		notebookSyncWatch:   true,
		fsWatch:             openFsWatch,
		folderWatch:         openFolderWatch,
		listenAgentSocket:   unixsock.ListenAtomically,
		clock:               stepclock.Process(),
		vitals:              machinevitals.New(stepclock.Process()),
		modules:             modules.NewStore(filepath.Join(config.DataDir(), "modules")),
		processes:           machinevitals.NewProcesses(stepclock.Process()),
		recentFilePruneGate: make(chan struct{}, 1),
		ptyRecovered:        make(chan struct{}),
		socketPath:          socketPath,
		pidPath:             pidPath,
		dataRoot:            dataRoot,
		wsHub:               newWSHub(),
		startedAt:           time.Now(),
		desktopTiles:        newDesktopTileDelivery(),
		tileDocuments:       newTileDocumentWatch(),
		viewRuns:            newViewRuns(),
		dataSets:            newDataSets(),
		logger:              logger,
		debugLogging:        logger != nil && logger.DebugEnabled(),
		ghRegistry:          github.NewClientRegistry(),

		pendingInitialWS: make(map[*wsClient]struct{}),
		gitHubHostsKnown: make(chan struct{}),
		startedCh:        make(chan struct{}),

		plugins:             newPluginRegistry(),
		pluginHealthEnabled: true,
		jobQueueRoleChanged: make(chan chan struct{}, 1),
		pluginDir:           pluginDirForSocket(socketPath),
	}
	d.modules.SetBuiltInGate("bots", d.botsRefusal)
	d.modules.SetBuiltInGate("about", d.surfacesRefusal)
	d.modules.SetBuiltInGate("pull-requests", d.surfacesRefusal)
	d.wireGitExecution(productionGitExecutorConfig)
	d.delegationWaitsForFirstTurn = true
	d.sessionTitleExec = d.execSessionTitle
	d.loginEnv = newLoginEnv(&d.life, d.logf)
	d.pluginStartEnded = make(chan struct{})
	d.codeNav = d.newCodeNavigation()
	d.adapt()
	return d
}

func (d *Daemon) startPTYBackend() error {
	shared, err := d.newSharedPTYHost()
	if err != nil {
		return fmt.Errorf("start the shared PTY host: %w", err)
	}
	if candidateErr := shared.SharedCandidateError(); candidateErr != nil && !shared.SharedArtifactReady() {
		d.logf("shared PTY host unavailable: %v; new terminals cannot start", candidateErr)
	}
	d.ptyBackend = shared
	d.sharedPTYHost = shared
	d.logf("using PTY backend: shared")
	return nil
}

func (d *Daemon) removeLegacyStateFile() {
	legacyPath := config.StatePath()
	if _, err := os.Stat(legacyPath); err == nil {
		os.Remove(legacyPath)
		d.logf("Removed legacy state file: %s", legacyPath)
	}
}

func (d *Daemon) Start() error {
	d.harnessWSListenerFD = os.Getenv("ATTN_HARNESS_WS_LISTENER_FD")
	_ = os.Unsetenv("ATTN_HARNESS_WS_LISTENER_FD")
	d.harnessDiagListenerFD = os.Getenv("ATTN_HARNESS_DIAG_LISTENER_FD")
	_ = os.Unsetenv("ATTN_HARNESS_DIAG_LISTENER_FD")
	if d.dataRoot == "" {
		d.dataRoot = filepath.Dir(d.socketPath)
	}
	if d.pendingInitialWS == nil {
		d.pendingInitialWS = make(map[*wsClient]struct{})
	}
	if d.gitHubHostsKnown == nil {
		d.gitHubHostsKnown = make(chan struct{})
	}
	if d.startedCh == nil {
		d.startedCh = make(chan struct{})
	}
	if d.plugins == nil {
		d.plugins = newPluginRegistry()
	}
	startSucceeded := false
	if err := d.acquirePIDLock(); err != nil {
		return fmt.Errorf("acquire PID lock: %w", err)
	}
	defer func() {
		if startSucceeded {
			return
		}
		d.Stop()
	}()
	if err := faultpoint.Connect(); err != nil {
		return err
	}
	d.loginEnv.Begin()
	d.initBrout()
	if d.daemonInstanceID == "" {
		instanceID, err := enrollment.EnsureDaemonID(d.dataRoot)
		if err != nil {
			return fmt.Errorf("ensure daemon instance id: %w", err)
		}
		d.daemonInstanceID = instanceID
	}
	if err := d.settleHomeMoveAtStart(); err != nil {
		return err
	}
	if err := d.openStore(); err != nil {
		return err
	}
	if err := d.ensureEnrollment(); err != nil {
		return fmt.Errorf("ensure enrollment record: %w", err)
	}
	d.resumeHomeMoveAtStart()
	d.home.Start(d)
	d.fenceHeldHome()
	d.emptyDesktops.grace = emptyDesktopGraceFromEnv()
	d.store.OnEmptyDesktop(d.desktopEmptied)
	d.initBuiltInModules()
	if d.runsHomeRole() {
		d.listHomeDesktops()
		d.sweepOrphanSurfaceTiles("")
	}
	d.removeLegacyStateFile()
	d.ensurePluginSupervisor()
	if err := d.startEventBus(); err != nil {
		return fmt.Errorf("start event bus: %w", err)
	}
	if d.runsHomeRole() {
		d.ensureGardenCollections()
		if err := d.adoptInlineSeedBodies(); err != nil {
			return fmt.Errorf("keep seed bodies from an older build: %w", err)
		}
	}
	if d.ptyBackend == nil {
		if err := d.startPTYBackend(); err != nil {
			return err
		}
	}
	d.loadTerminals()
	if d.clientToken == "" {
		token, err := config.EnsureClientToken(d.dataRoot)
		if err != nil {
			return fmt.Errorf("ensure client token: %w", err)
		}
		d.clientToken = token
	}
	d.agentKey = loadAgentKey(d.dataRoot)
	if d.agentKey.err != nil {
		d.logf("agent tools refuse every call: %v", d.agentKey.err)
	}
	if err := d.dropStaleCopyBeforeStart(); err != nil {
		d.logf("drop the copy of terminals run for another home: %v", err)
	}
	d.applyHeadlessContextWindowCap()
	d.applyHeadlessTasksMode()
	pausepoint.At(pausepoint.DaemonEnrollmentLoaded)
	if d.runsHomeRole() {
		d.copyImagesOfAsksOpenedBeforeImagesTravelled()
	}
	if d.homeMoveIdle() == "" {
		if err := d.recoverAttachments(); err != nil {
			d.logf("attachment recovery incomplete: %v", err)
		}
	}
	d.reapStrandedPluginRuntimes()
	d.reapModulePrograms()
	d.recoverInterruptedPluginSwaps()
	d.refreshDeclarativePlugins()
	var updateRunAtStart *store.UpdateRun
	if d.homeMoveIdle() == "" {
		d.failRunOfOtherMachines()
		updateRunAtStart = d.latestUpdateRun()
	}
	if err := d.startBridgeSocket(); err != nil {
		return fmt.Errorf("start bridge socket: %w", err)
	}
	if err := d.startReverseBridgeSocket(); err != nil {
		return fmt.Errorf("start reverse bridge socket: %w", err)
	}
	d.configureHomeDial()
	if d.enrollmentStatus().IsHome() {
		d.configureOutposts()
	}
	run, previous, err := d.beginRun(time.Now())
	if err != nil {
		d.logf("daemon run: %v", err)
	}
	d.run = run
	d.configureAnalytics()
	d.configurePhoneAccess()
	d.recordAnalytics(analytics.StreamSample, "daemon_start", d.run.ID, previous)
	if d.runsHomeRole() {
		d.ensureCrewCollections()
		d.importCrewHomes()
		d.ensureChiefs()
		d.settleHiddenHomeDesktops()
		d.removeEmptyDesktops()
	}
	d.setRecovering(true)
	defer func() {
		if !startSucceeded {
			d.setRecovering(false)
		}
	}()

	previousRunSessions := d.storedSessionIDs()
	if d.homeMoveIdle() == "" {
		d.noticeCommandsCutByRestart()
	}
	if d.listener == nil {
		unixListener, err := unixsock.ListenAtomically(d.socketPath)
		if err != nil {
			return err
		}
		d.listener = unixListener
	}
	if err := d.dropStaleCopy(); err != nil {
		return fmt.Errorf("refresh enrollment before serving commands: %w", err)
	}
	listener := d.listener
	d.log("daemon started")
	d.wsHub.logf = d.logf
	d.seedSessionLifecycles()
	for _, session := range d.store.List("") {
		d.startSessionMonitor(session.ID)
	}
	d.reapStrandedLanguageServers()
	d.life.Go("followLoginEnv", d.followLoginEnv)

	d.life.Go("runDesktopTileContent", func() { d.runDesktopTileContent(d.life.Done()) })
	d.life.Go("runTileDocumentWatcher", func() { d.runTileDocumentWatcher(d.life.Done()) })
	d.life.Go("removeOrphanViewValues", removeOrphanViewValues)
	d.life.Go("runDataSets", func() { d.runDataSets(d.life.Done()) })
	d.life.Go("tileDocumentsHere", func() { d.keepTileDocumentsWatched(d.life.Context(), "", nil) })
	d.startViewFollows()
	if d.runsHomeRole() {
		d.startModulePrograms()
	}

	if hooks, ok := d.ptyBackend.(ptybackend.LifecycleHooks); ok {
		hooks.SetExitHandler(func(info ptybackend.ExitInfo) { d.handlePTYExit(info) })
		hooks.SetStateHandler(d.handlePTYState)
	}
	if hooks, ok := d.ptyBackend.(ptybackend.TitleHooks); ok {
		hooks.SetTitleHandler(d.handlePTYTitle)
	}

	d.initHTTPServer()
	if err := d.listenHTTP(); err != nil {
		d.logf("%v", err)
		return err
	}
	httpListener := d.httpListener
	d.life.Go("runHTTPServer", func() { d.runHTTPServer(httpListener) })
	d.maybeStartDiagServer()

	gitHubCLIChecked := make(chan struct{})
	d.life.Go("refreshGitHubHosts", func() {
		defer close(d.gitHubHostsKnown)
		cliUsable := d.checkGitHubCLI()
		discover := func() {
			if err := d.discoverGitHubHosts(cliUsable); err != nil {
				d.logf("Initial GitHub host discovery failed: %v", err)
			}
		}
		if mockGitHubURL() != "" {
			discover()
			close(gitHubCLIChecked)
		} else {
			close(gitHubCLIChecked)
			discover()
		}
		d.life.Go("pollPRs", d.pollPRs)
		d.life.Go("refreshGitHubHostsLoop", d.refreshGitHubHostsLoop)
	})
	recoveryStartedAt := time.Now()

	d.life.Go("monitorBranches", d.monitorBranches)

	d.startHarnesses(d.life.Context())
	queueStarted := make(chan error, 1)
	if !d.life.Go("jobQueue", func() {
		role := d.jobQueueRole()
		err := d.startJobQueueAs(role)
		queueStarted <- err
		if err != nil {
			return
		}
		for {
			select {
			case <-d.life.Done():
				d.stopJobQueue()
				return
			case settled := <-d.jobQueueRoleChanged:
				if current := d.jobQueueRole(); current != role {
					d.stopJobQueue()
					if err := d.startJobQueueAs(current); err != nil {
						d.logf("background jobs after enrollment change: %v", err)
					}
					role = current
				}
				if settled != nil {
					close(settled)
				}
			}
		}
	}) {
		return errDaemonStopping
	}
	if err := <-queueStarted; err != nil {
		return err
	}

	d.watchRecoveredLaunches()
	leftovers := d.claimLeftoverSaves()
	d.life.Go("startupRecovery", func() {
		pausepoint.At(pausepoint.DaemonStartupRecovery)
		if d.stopping() {
			d.logf("startup recovery skipped: the daemon is stopping; the next daemon recovers")
			return
		}
		d.settleLeftoverSaves(leftovers)
		d.performStartupPTYRecovery(previousRunSessions, recoveryStartedAt)
		if d.homeMoveIdle() == "" {
			d.settleAskTerminals()
		}
		if d.runsHomeRole() {
			if err := d.store.EndRunningAskCommandRuns(recoveryStartedAt, "attn restarted while it ran"); err != nil {
				d.logf("ask commands: ending the runs no daemon watches: %v", err)
			}
			if err := d.store.EndRunningModuleCommandRuns(recoveryStartedAt, runEndedWithTheHome); err != nil {
				d.logf("module commands: ending the runs no daemon watches: %v", err)
			}
		}
		if d.homeMoveIdle() == "" {
			d.settleStartupMoveCheckTerminals()
		}
		d.recoverHarnesses(context.Background(), harness.RecoverMonitors)
		d.reconcileOutpostCommandTerminals()
		if d.stopping() {
			return
		}
		if d.runsHomeRole() {
			d.resumeLaunches()
		}
		d.upgradeStaleTerminals()
		d.monitors().registry.ResolveDue(time.Now())
		d.life.Go("runSessionResolver", d.monitors().registry.Run)
		d.life.Go("validateSharedPTYHostAfterRecovery", d.validateSharedPTYHostAfterRecovery)
		if d.stopping() {
			return
		}
		if d.runsHomeRole() {
			d.lockGardenRoles()
			gardenBellErr := d.discardAllIneligibleGardenSeedBellsLocked()
			d.unlockGardenRoles()
			if gardenBellErr != nil {
				d.logf("Garden seed mailbox startup reconciliation failed; queued updates remain undelivered: %v", gardenBellErr)
			} else {
				d.recoverInbox()
			}
		}
		select {
		case <-gitHubCLIChecked:
		case <-d.life.Done():
			return
		}
		if d.runsHomeRole() && !d.recoverAutomationsAtStart() {
			return
		}
		maintenanceHeld := d.clock.Hold()
		d.setRecovering(false)
		d.startPermanentMaintenance()
		maintenanceHeld()
		if d.homeMoveIdle() == "" {
			d.life.Go("reconcileUpdateRun", func() { d.reconcileUpdateRun(updateRunAtStart) })
		}
		if d.runsHomeRole() {
			d.resumePendingDelegations()
			d.reviveRecoverableAgents("")
			d.startAttentionCheckpoints()
		}
		d.settleEndedMove()
	})

	d.signalStarted()
	if d.runsHomeRole() {
		d.life.Go("reconcileSeedFileObservations", func() {
			if err := d.reconcileSeedFileObservations(); err != nil {
				d.logf("Garden seed file startup reconciliation incomplete: %v", err)
			}
		})
	}
	startSucceeded = true

	for {
		select {
		case <-d.life.Done():
			return nil
		default:
		}

		conn, err := listener.Accept()
		if err != nil {
			select {
			case <-d.life.Done():
				return nil
			default:
				d.logf("accept error: %v", err)
				continue
			}
		}

		goTransport(func() { d.handleConnection(conn) })
	}
}

func (d *Daemon) storedSessionIDs() map[protocol.SessionID]struct{} {
	ids := make(map[protocol.SessionID]struct{})
	for _, session := range d.store.List("") {
		ids[session.ID] = struct{}{}
	}
	return ids
}

func (d *Daemon) pruneSessionsWithoutPTY(previousRunSessions map[protocol.SessionID]struct{}, recoveryStartedAt time.Time) int {
	if d.store == nil {
		return 0
	}

	liveIDs := d.liveSessions(context.Background())

	sessions := d.store.List("")
	removed := 0
	recoverable := 0
	for _, listed := range sessions {
		if _, fromPreviousRun := previousRunSessions[listed.ID]; !fromPreviousRun || !d.runsHere(listed) {
			continue
		}
		if _, ok := liveIDs[listed.ID]; ok {
			continue
		}
		lease := d.lockSessionLifecycle(listed.ID)
		session := d.store.Get(listed.ID)
		if session == nil || !d.runsHere(session) || d.serverOwns(session.ID) || d.sessionPhase(context.Background(), session.ID) != sessionPhaseRecoverable {
			lease.unlock()
			continue
		}
		if sessionUpdatedAfter(session, recoveryStartedAt) {
			lease.unlock()
			continue
		}
		d.releaseExitedCrewBinding(session.ID)
		if d.store.GetSessionExit(session.ID) != nil {
			lease.unlock()
			continue
		}
		if d.canReviveSession(session) {
			if session.State != protocol.SessionStateRecoverable {
				d.applyState(session.ID, sessionmonitor.Change{
					State: string(protocol.SessionStateRecoverable),
					Cause: sessionmonitor.StartupRecovery{},
				})
				d.markSessionRecoverable(session.ID)
				recoverable++
			}
			lease.unlock()
			continue
		}
		d.removeReapedSession(session.ID)
		lease.unlock()
		removed++
	}
	if recoverable > 0 {
		d.logf("marked %d sessions as recoverable on startup", recoverable)
	}
	return removed
}

func (d *Daemon) canReviveSession(session *protocol.Session) bool {
	if session == nil || d.store == nil {
		return false
	}
	if d.store.SessionCloseIntentional(session.ID) {
		return false
	}
	if _, ok := d.store.LaunchIntent(session.ID); !ok {
		return false
	}
	return d.sessionConversationSurvives(session)
}

func (d *Daemon) sessionConversationSurvives(session *protocol.Session) bool {
	if d.serverOwns(session.ID) && d.serverConversation(session.ID) != "" {
		return true
	}
	if session.Agent == protocol.AgentShellValue {
		return true
	}
	resumeID := d.resumeTarget(session.Agent, session.ID, "")
	place := d.sessionPlace(session.ID)
	if host := place.Outpost(); host != "" {
		readiness, err := d.placedConversationReadiness(session.ID, host, session.Agent, session.Kind, session.ProfileID, resumeID, false)
		if err != nil {
			d.logf("recovery: keeping session %s after conversation lookup on %s failed: %v", session.ID, host, err)
			return true
		}
		if readiness.Known {
			return true
		}
	} else if place.IsLocal() && resumeID != "" {
		if !d.knowsHarness(session.Agent) {
			return true
		}
		dir := d.localDirectory(session)
		directory := checkout.Local(dir)
		ref := harness.ConversationRef{
			Harness:    harness.ID(session.Agent),
			Session:    session.ID,
			ID:         resumeID,
			Dir:        dir,
			DirMissing: dir != "" && (directory.Missing() || directory.Err() != nil),
		}
		if avail := d.conversationResumable(ref, session.Kind); avail.Resumable || avail.CheckFailed {
			return true
		}
	}
	return d.store.GetAgentDriverRun(session.ID).RunID != "" ||
		strings.TrimSpace(d.store.GetAgentMetadata(session.ID)) != ""
}

func (d *Daemon) performStartupPTYRecovery(previousRunSessions map[protocol.SessionID]struct{}, recoveryStartedAt time.Time) {

	recoveryReport, recoverErr := d.recoverPTYBackend(10 * time.Second)
	if recoverErr != nil {
		d.logf("PTY backend recovery failed: %v", recoverErr)
		d.addWarning(warnWorkerRecoveryPartial, fmt.Sprintf("PTY recovery failed: %v", recoverErr))
	} else {
		d.logf(
			"PTY recovery summary: recovered=%d pruned=%d missing=%d failed=%d",
			recoveryReport.Recovered,
			recoveryReport.Pruned,
			recoveryReport.Missing,
			recoveryReport.Failed,
		)
		if recoveryReport.Missing > 0 {
			d.addWarning(
				warnWorkerRecoveryPartial,
				fmt.Sprintf("PTY recovery skipped %d workers due to transient unavailability.", recoveryReport.Missing),
			)
		}
	}
	if recoverErr == nil && recoveryReport.Missing == 0 && recoveryReport.Failed == 0 {
		d.sweepAdapterTerminals(context.Background())
	}

	d.recoverHarnesses(context.Background(), harness.RecoverProcesses)
	if _, ok := d.ptyBackend.(ptybackend.RecoverableRuntime); ok {
		d.reconcileStartupWorkerSessions(recoveryReport, recoverErr, previousRunSessions, recoveryStartedAt)
		d.recoverHarnesses(context.Background(), harness.RecoverViews)
		d.restoreTranscriptWatchers()
		d.replayPendingConversations()
		d.pruneRuntimesWithoutSession(context.Background())
		return
	}

	removedSessions := d.pruneSessionsWithoutPTY(previousRunSessions, recoveryStartedAt)
	if removedSessions > 0 {
		d.logf("pruned %d stale sessions without live PTY on startup", removedSessions)
		d.addWarning(
			warnStaleSessionsPruned,
			fmt.Sprintf("Removed %d stale sessions from a previous daemon run because no live PTY was found.", removedSessions),
		)
	}
	d.recoverHarnesses(context.Background(), harness.RecoverViews)
	d.pruneRuntimesWithoutSession(context.Background())
	d.restoreTranscriptWatchers()
}

func (d *Daemon) pruneRuntimesWithoutSession(ctx context.Context) {
	if d.store == nil {
		return
	}
	for terminal := range d.liveTerminals(ctx) {
		if _, shown := d.shownIn(terminal); shown || d.adapterTerminal(terminal) {
			continue
		}
		pending := false
		for _, raw := range d.store.PendingSessionConversations() {
			for _, conversation := range decodePendingConversations(raw) {
				pending = pending || conversation.Terminal == terminal
			}
		}
		if pending {
			continue
		}
		if err := d.removePTYSession(terminal); err != nil {
			d.logf("pruning terminal %s without a session failed: %v", terminal, err)
		}
	}
}

func (d *Daemon) recoverPTYBackend(timeout time.Duration) (ptybackend.RecoveryReport, error) {
	recoveryCtx, cancelRecovery := context.WithTimeout(context.Background(), timeout)
	defer cancelRecovery()
	return d.ptyBackend.Recover(recoveryCtx)
}

func (d *Daemon) reconcileStartupWorkerSessions(recoveryReport ptybackend.RecoveryReport, recoverErr error, previousRunSessions map[protocol.SessionID]struct{}, recoveryStartedAt time.Time) {
	allowIdleDemotion := recoverErr == nil && recoveryReport.Missing == 0 && recoveryReport.Failed == 0
	if !allowIdleDemotion {
		for attempt := 1; attempt <= startupRecoveryRetryMax; attempt++ {
			if d.stopping() {
				return
			}
			retryReport, retryErr := d.recoverPTYBackend(5 * time.Second)
			if retryErr == nil && retryReport.Missing == 0 && retryReport.Failed == 0 {
				recoveryReport = retryReport
				recoverErr = nil
				allowIdleDemotion = true
				d.logf(
					"PTY recovery stabilized after retry %d: recovered=%d pruned=%d missing=%d failed=%d",
					attempt,
					retryReport.Recovered,
					retryReport.Pruned,
					retryReport.Missing,
					retryReport.Failed,
				)
				break
			}
			d.logf("PTY recovery retry %d incomplete: err=%v missing=%d failed=%d", attempt, retryErr, retryReport.Missing, retryReport.Failed)
			if attempt < startupRecoveryRetryMax {
				time.Sleep(startupRecoveryRetryDelay)
			}
		}
	}

	reconcile := d.recoverSessions(context.Background(), recoveryRules{
		allowIdleDemotion:     allowIdleDemotion,
		allowTombstoneCleanup: allowIdleDemotion,
		previousRunSessions:   previousRunSessions,
		startedAt:             recoveryStartedAt,
	})
	if reconcile.Created > 0 || reconcile.StateUpdated > 0 || reconcile.MarkedIdle > 0 || reconcile.MarkedRecoverable > 0 || reconcile.Reaped > 0 || reconcile.SkippedIdle > 0 || reconcile.SkippedRecent > 0 || reconcile.SkippedShell > 0 || reconcile.LikelyAlive > 0 || reconcile.LivenessUnknown > 0 || reconcile.MissingMetadata > 0 {
		d.logf(
			"worker session reconciliation summary: created=%d state_updated=%d marked_idle=%d marked_recoverable=%d reaped=%d skipped_idle=%d skipped_recent=%d skipped_shell=%d likely_alive=%d liveness_unknown=%d missing_metadata=%d",
			reconcile.Created,
			reconcile.StateUpdated,
			reconcile.MarkedIdle,
			reconcile.MarkedRecoverable,
			reconcile.Reaped,
			reconcile.SkippedIdle,
			reconcile.SkippedRecent,
			reconcile.SkippedShell,
			reconcile.LikelyAlive,
			reconcile.LivenessUnknown,
			reconcile.MissingMetadata,
		)
	}
	if reconcile.SkippedIdle > 0 {
		d.addWarning(
			warnWorkerRecoveryPartial,
			fmt.Sprintf("Deferred marking %d tracked sessions idle because PTY recovery was incomplete.", reconcile.SkippedIdle),
		)
	}
	if reconcile.MarkedRecoverable > 0 {
		d.addWarning(
			warnStaleSessionMissingWorker,
			fmt.Sprintf("%d sessions can be recovered from a previous daemon run.", reconcile.MarkedRecoverable),
		)
	}
	if reconcile.Reaped > 0 {
		d.addWarning(
			warnStaleSessionsPruned,
			fmt.Sprintf("Removed %d non-recoverable sessions from a previous daemon run.", reconcile.Reaped),
		)
	}
	if reconcile.MarkedIdle > 0 {
		d.addWarning(
			warnStaleSessionMissingWorker,
			fmt.Sprintf("%d tracked sessions were expected to be running but no worker was recovered; they were marked idle.", reconcile.MarkedIdle),
		)
	}
	if reconcile.MissingMetadata > 0 {
		d.addWarning(
			warnWorkerRecoveryPartial,
			fmt.Sprintf("Recovered workers were missing metadata for %d sessions.", reconcile.MissingMetadata),
		)
	}
	if reconcile.LikelyAlive > 0 {
		d.addWarning(
			warnWorkerRecoveryPartial,
			fmt.Sprintf("Retained %d sessions in non-idle state because worker liveness signals were still present.", reconcile.LikelyAlive),
		)
	}
	if reconcile.LivenessUnknown > 0 {
		d.addWarning(
			warnWorkerRecoveryPartial,
			fmt.Sprintf("Retained %d sessions in non-idle state because worker liveness checks were inconclusive.", reconcile.LivenessUnknown),
		)
	}
	if reconcile.SkippedRecent > 0 {
		d.addWarning(
			warnWorkerRecoveryPartial,
			fmt.Sprintf("Retained %d sessions in non-idle state because they were updated after recovery started.", reconcile.SkippedRecent),
		)
	}
	if reconcile.SkippedIdle > 0 || reconcile.SkippedRecent > 0 || reconcile.LivenessUnknown > 0 || reconcile.MissingMetadata > 0 {
		d.scheduleDeferredWorkerReconciliation(previousRunSessions, recoveryStartedAt)
	}
}

type recoveryRules struct {
	host                  string
	allowIdleDemotion     bool
	allowTombstoneCleanup bool
	previousRunSessions   map[protocol.SessionID]struct{}
	placements            map[protocol.SessionID][]harness.TerminalID
	startedAt             time.Time
}

type machineReport struct {
	live         map[protocol.SessionID]liveTerminal
	probes       map[protocol.SessionID]livenessProbe
	stateUpdated []protocol.SessionID
}

type liveTerminal struct {
	terminal harness.TerminalID
	link     bool
	info     ptybackend.SessionInfo
	haveInfo bool
}

type livenessProbe struct {
	likelyAlive bool
	err         error
}

func (d *Daemon) recoverSessions(ctx context.Context, rules recoveryRules) workerReconcileReport {
	if d.store == nil || d.ptyBackend == nil {
		return workerReconcileReport{}
	}
	machine := d.recoverMachine(ctx)
	var sessions []protocol.SessionID
	for _, session := range d.store.List("") {
		if d.runsHere(session) {
			sessions = append(sessions, session.ID)
		}
	}
	return d.recoverRecords(machine, sessions, rules)
}

func (d *Daemon) placedLiveTerminals(ctx context.Context) map[protocol.SessionID]liveTerminal {
	placed := make(map[protocol.SessionID]liveTerminal)
	for terminalID := range d.liveTerminals(ctx) {
		sessionID, ok := d.terminals().Showing(terminalID)
		if !ok {
			d.logf("worker reconciliation left runtime %s to the orphan prune: no session owns it", terminalID)
			continue
		}
		placed[sessionID] = liveTerminal{terminal: terminalID, link: d.adapterTerminal(terminalID)}
	}
	return placed
}

func (d *Daemon) recoverMachine(ctx context.Context) machineReport {
	report := machineReport{live: d.placedLiveTerminals(ctx), probes: make(map[protocol.SessionID]livenessProbe)}

	infoProvider, _ := d.ptyBackend.(ptybackend.SessionInfoProvider)
	for sessionID, live := range report.live {
		if live.link {
			continue
		}
		existing := d.store.Get(sessionID)
		if existing == nil && d.store.SessionClosed(sessionID) {
			continue
		}
		if infoProvider != nil {
			if info, err := infoProvider.SessionInfo(ctx, live.terminal); err == nil {
				d.handlePTYTitle(live.terminal, info.Title)
				live.info, live.haveInfo = info, true
				report.live[sessionID] = live
			}
		}
		if existing != nil && d.resumeMonitor(existing, live) {
			report.stateUpdated = append(report.stateUpdated, sessionID)
		}
	}

	if prober, ok := d.ptyBackend.(ptybackend.SessionLivenessProber); ok {
		for _, session := range d.store.List("") {
			if _, live := report.live[session.ID]; live {
				continue
			}
			likelyAlive, err := prober.SessionLikelyAlive(ctx, d.primaryTerminal(session.ID))
			report.probes[session.ID] = livenessProbe{likelyAlive: likelyAlive, err: err}
		}
	}
	return report
}

func (d *Daemon) resumeMonitor(existing *protocol.Session, live liveTerminal) (stateUpdated bool) {
	sessionID := existing.ID
	monitor := d.startSessionMonitor(sessionID)
	d.touchSession(sessionID)
	if existing.State == protocol.SessionStateWaitingInput && !protocol.Deref(existing.ConversationStarted) && monitor.ResumeAtFolderTrustQuestion(existing.Agent, live.terminal) {
		return false
	}
	if existing.State == protocol.SessionStateScheduled || !live.haveInfo {
		return false
	}
	if run := d.store.GetAgentDriverRun(sessionID); run.RunID != "" &&
		(d.signalsOf(existing.Agent, existing.Kind).StateAuthority == harness.StateByHarness ||
			existing.State == protocol.SessionStateWaitingInput ||
			existing.State == protocol.SessionStatePendingApproval) {
		return false
	}
	nextState, ok := sessionStateFromRecoveredInfo(live.info, d.signalsOf(harnessID(live.info.Agent), harness.Terminal))
	if !ok && !sessionmonitor.ResolverOwnedStates[existing.State] {
		nextState, ok = protocol.SessionStateLaunching, true
	}
	if ok && existing.State != nextState {
		d.applyState(sessionID, sessionmonitor.Change{
			State: string(nextState),
			Cause: sessionmonitor.StartupRecovery{},
		})
		stateUpdated = true
	}
	d.seedRecoveredEvidence(sessionID, existing, live.info)
	return stateUpdated
}

func (d *Daemon) recoverRecords(machine machineReport, sessions []protocol.SessionID, rules recoveryRules) workerReconcileReport {
	report := workerReconcileReport{}
	for _, sessionID := range machine.stateUpdated {
		report.StateUpdated++
		report.markChanged(sessionID)
	}

	for sessionID, live := range machine.live {
		if live.link {
			continue
		}
		existing := d.store.Get(sessionID)
		intentionalClose, intentErr := d.store.SessionCloseIntentionalChecked(sessionID)
		if intentErr != nil {
			d.logf("worker reconciliation skipped session %s: %v", sessionID, intentErr)
			report.LivenessUnknown++
			continue
		}
		if intentionalClose {
			teardown := d.resumeSessionTeardown(sessionID)
			if teardown != nil {
				d.terminateSessionAsync(sessionID, syscall.SIGTERM, teardown)
			}
			if existing != nil {
				report.Reaped++
				report.markChanged(sessionID)
			}
			continue
		}
		if existing != nil {
			d.store.ClearSessionIntentionalClose(sessionID)
			continue
		}
		if d.store.SessionClosed(sessionID) {
			d.logf("worker reconciliation stopped runtime %s: its session is closed", sessionID)
			d.terminateSession(sessionID, syscall.SIGTERM)
			continue
		}
		d.adoptLiveTerminal(sessionID, live, &report)
	}

	if rules.allowTombstoneCleanup {
		for _, sessionID := range d.store.SessionTeardownIntentIDs() {
			host, copied, _ := d.store.SessionHost(sessionID)
			if d.machineFor(host).Outpost() != rules.host || copied {
				continue
			}
			if _, live := machine.live[sessionID]; live {
				continue
			}
			existing := d.store.Get(sessionID)
			teardown := d.resumeSessionTeardown(sessionID)
			if teardown != nil {
				notified := d.notifyPreparedPluginDriverSessionClosed(sessionID, teardown, syscall.SIGTERM)
				if notified {
					d.store.ClearSessionIntentionalClose(sessionID)
					d.markSessionClosed(sessionID)
				}
				teardown.releaseLifecycle()
				if !notified {
					continue
				}
			}
			if existing != nil {
				report.Reaped++
				report.markChanged(sessionID)
			}
		}
	}

	for _, sessionID := range sessions {
		d.recoverMissingSession(sessionID, machine, rules, &report)
	}

	return report
}

func (d *Daemon) recoverMissingSession(sessionID protocol.SessionID, machine machineReport, rules recoveryRules, report *workerReconcileReport) {
	if _, fromPreviousRun := rules.previousRunSessions[sessionID]; !fromPreviousRun {
		return
	}
	if _, ok := machine.live[sessionID]; ok {
		return
	}
	lease := d.lockSessionLifecycle(sessionID)
	defer lease.unlock()
	if rules.placements != nil && !slices.Equal(rules.placements[sessionID], d.terminalsOf(sessionID)) {
		report.SkippedRecent++
		return
	}
	switch d.sessionLifecyclePhase(sessionID) {
	case sessionPhaseClosing, sessionPhaseClosed, sessionPhaseLaunching, sessionPhaseHidden:
		return
	}
	if d.hidden(sessionID) {
		return
	}
	session := d.store.Get(sessionID)
	if session == nil {
		return
	}
	if d.serverOwns(sessionID) {
		return
	}
	if sessionUpdatedAfter(session, rules.startedAt) || d.terminals().startedAfter(sessionID, rules.startedAt) {
		report.SkippedRecent++
		return
	}
	if probe, probed := machine.probes[sessionID]; probed {
		if probe.err != nil {
			d.logf("worker liveness probe failed for session %s: %v", sessionID, probe.err)
			report.LivenessUnknown++
			return
		}
		if probe.likelyAlive {
			report.LikelyAlive++
			return
		}
	}
	if !rules.allowIdleDemotion {
		report.SkippedIdle++
		return
	}
	d.releaseExitedCrewBinding(sessionID)
	if d.store.GetSessionExit(sessionID) != nil {
		return
	}
	if d.canReviveSession(session) {
		if session.State == protocol.SessionStateRecoverable {
			return
		}
		where := "this machine"
		if rules.host != "" {
			where = "outpost " + rules.host
		}
		d.logf("recovery: session %s has no running terminal on %s; it is recoverable", sessionID, where)
		d.recoverSessionState(sessionID)
		report.StateUpdated++
		report.MarkedRecoverable++
		report.markChanged(sessionID)
	} else {
		d.removeReapedSession(sessionID)
		report.Reaped++
		report.markChanged(sessionID)
	}
}

func (d *Daemon) adoptLiveTerminal(sessionID protocol.SessionID, live liveTerminal, report *workerReconcileReport) {
	if !live.haveInfo {
		report.MissingMetadata++
		return
	}
	info := live.info
	switch harnessID(info.Agent) {
	case protocol.AgentShellValue:
		report.SkippedShell++
		return
	case "":
		report.MissingMetadata++
		return
	}

	now := string(protocol.TimestampNow())
	directory := strings.TrimSpace(info.CWD)
	if directory == "" {
		report.MissingMetadata++
		return
	}
	state, ok := sessionStateFromRecoveredInfo(info, d.signalsOf(harnessID(info.Agent), harness.Terminal))
	if !ok {
		state = protocol.SessionStateLaunching
	}

	profile, err := d.store.MostRecentlyUsedProfile()
	if err != nil {
		d.logf("worker reconciliation left runtime %s without a session row: no profile to adopt it into: %v", sessionID, err)
		report.MissingMetadata++
		return
	}
	recoveredSession := &protocol.Session{
		ID:             sessionID,
		Agent:          harnessID(info.Agent),
		Directory:      directory,
		ProfileID:      profile.ID,
		State:          state,
		StateSince:     now,
		StateUpdatedAt: now,
		LastSeen:       now,
	}
	if err := d.worktreeMaintenance.ProtectFromAutomaticCleanup(context.Background(), func(foregroundCleanupProtection) error {
		if err := d.store.AddChecked(recoveredSession, ""); err != nil {
			return err
		}
		return d.placeLaunchedSession(recoveredSession, &launchPlacement{reopen: true}).err
	}); err != nil {
		d.logf("worker reconciliation could not adopt runtime %s: %v", sessionID, err)
		report.MissingMetadata++
		return
	}
	d.markSessionLive(sessionID)
	d.startSessionMonitorSeeded(recoveredSession, sessionmonitor.Evidence{})
	report.Created++
	report.markChanged(sessionID)
}

func (d *Daemon) scheduleDeferredWorkerReconciliation(previousRunSessions map[protocol.SessionID]struct{}, recoveryStartedAt time.Time) {
	d.life.Go("runDeferredWorkerReconciliation", func() {
		d.runDeferredWorkerReconciliation(deferredRecoveryMaxAttempts, deferredRecoveryRetryInterval, previousRunSessions, recoveryStartedAt)
	})
}

func (d *Daemon) runDeferredWorkerReconciliation(maxAttempts int, retryInterval time.Duration, previousRunSessions map[protocol.SessionID]struct{}, recoveryStartedAt time.Time) {
	if d.ptyBackend == nil || maxAttempts <= 0 {
		return
	}
	if _, ok := d.ptyBackend.(ptybackend.RecoverableRuntime); !ok {
		return
	}

	for attempt := 1; attempt <= maxAttempts; attempt++ {
		select {
		case <-d.life.Done():
			return
		default:
		}
		if attempt > 1 && retryInterval > 0 {
			select {
			case <-d.life.Done():
				return
			case <-time.After(retryInterval):
			}
		}

		recoveryCtx, cancel := context.WithTimeout(context.Background(), deferredRecoveryRPCTimeout)
		recoveryReport, recoverErr := d.ptyBackend.Recover(recoveryCtx)
		cancel()

		fullyRecovered := recoverErr == nil && recoveryReport.Missing == 0 && recoveryReport.Failed == 0
		forceIdleDemotion := attempt == maxAttempts
		if !fullyRecovered && !forceIdleDemotion {
			d.logf("deferred PTY recovery attempt %d incomplete: err=%v missing=%d failed=%d", attempt, recoverErr, recoveryReport.Missing, recoveryReport.Failed)
			continue
		}

		reconcile := d.recoverSessions(context.Background(), recoveryRules{
			allowIdleDemotion:     true,
			allowTombstoneCleanup: fullyRecovered,
			previousRunSessions:   previousRunSessions,
			startedAt:             recoveryStartedAt,
		})
		d.publishSessionsReconciled(reconcile)
		if reconcile.MarkedRecoverable > 0 {
			d.addWarning(
				warnStaleSessionMissingWorker,
				fmt.Sprintf("%d sessions can be recovered from a previous daemon run.", reconcile.MarkedRecoverable),
			)
		}
		if reconcile.Reaped > 0 {
			d.addWarning(
				warnStaleSessionsPruned,
				fmt.Sprintf("Removed %d non-recoverable sessions from a previous daemon run.", reconcile.Reaped),
			)
		}
		if reconcile.MarkedIdle > 0 {
			d.addWarning(
				warnStaleSessionMissingWorker,
				fmt.Sprintf("%d tracked sessions were expected to be running but no worker was recovered; they were marked idle.", reconcile.MarkedIdle),
			)
		}
		if !fullyRecovered {
			d.addWarning(
				warnWorkerRecoveryPartial,
				fmt.Sprintf(
					"Forced stale-session reconciliation after %d deferred PTY recovery attempts (missing=%d failed=%d).",
					maxAttempts,
					recoveryReport.Missing,
					recoveryReport.Failed,
				),
			)
		}
		if reconcile.LivenessUnknown > 0 {
			d.addWarning(
				warnWorkerRecoveryPartial,
				fmt.Sprintf("Deferred stale-session idle demotion for %d sessions because liveness checks remained inconclusive.", reconcile.LivenessUnknown),
			)
		}
		if reconcile.SkippedRecent > 0 {
			d.addWarning(
				warnWorkerRecoveryPartial,
				fmt.Sprintf("Deferred stale-session idle demotion for %d sessions that were updated after recovery began.", reconcile.SkippedRecent),
			)
		} else if reconcile.MarkedIdle > 0 || reconcile.MarkedRecoverable > 0 || reconcile.Reaped > 0 {
			d.logf("deferred worker reconciliation: marked_idle=%d marked_recoverable=%d reaped=%d", reconcile.MarkedIdle, reconcile.MarkedRecoverable, reconcile.Reaped)
		}
		d.reviveRecoverableAgents("")
		return
	}
}

func stampSessionTimestamps(session *protocol.Session, now string) {
	if strings.TrimSpace(session.StateSince) == "" {
		session.StateSince = now
	}
	if strings.TrimSpace(session.StateUpdatedAt) == "" {
		session.StateUpdatedAt = now
	}
	if strings.TrimSpace(session.LastSeen) == "" {
		session.LastSeen = now
	}
}

func sessionUpdatedAfter(session *protocol.Session, cutoff time.Time) bool {
	if session == nil || cutoff.IsZero() {
		return false
	}
	updatedAt := protocol.Timestamp(session.StateUpdatedAt).Time()
	if updatedAt.IsZero() {
		return false
	}
	return updatedAt.After(cutoff)
}

func sessionStateFromRecoveredInfo(info ptybackend.SessionInfo, signals harness.Signals) (protocol.SessionState, bool) {
	switch {
	case !info.Running:
		return protocol.SessionStateIdle, true
	case signals.ForgetsRecoveredClaim:
		return "", false
	case info.State == protocol.StateWaitingInput:
		return protocol.SessionStateWaitingInput, true
	case info.State == protocol.StatePendingApproval:
		return protocol.SessionStatePendingApproval, true
	}
	return "", false
}

func (d *Daemon) Stop() {
	d.stopOnce.Do(d.stop)
}

func (d *Daemon) stop() {
	d.log("daemon stopping")
	d.home.Stop()
	d.life.end()
	if d.listener != nil {
		d.listener.Close()
		d.listener = nil
		os.Remove(d.socketPath)
	}
	d.wsHub.closeAll()
	if d.httpServer != nil {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		d.httpServer.Shutdown(ctx)
	}
	if d.httpListener != nil {
		d.httpListener.Close()
	}
	if d.diagServer != nil {
		_ = d.diagServer.Close()
	}
	d.closeBroutEndpoint()
	d.stopHarnesses()
	d.stopViewFollows()
	d.life.wait(d.logf)
	d.stopMonitorCatchUps()
	d.codeNav.Stop()
	d.closeGitExecution(ErrGitExecutorClosed)
	if d.ptyBackend != nil {
		_ = d.ptyBackend.Shutdown(context.Background())
	}
	d.monitors().registry.Close()
	d.stopRootWatchers()
	d.stopEventBus()
	d.stopInstalledPlugins()
	d.leaveModulePrograms()
	d.monitors().registry.StopTranscriptWatchers()

	d.stopInbox()
	d.stopAutoSettleTimers()
	d.closeChatAgents()
	pausepoint.At(pausepoint.DaemonStoreClosing)
	if d.store != nil {
		if err := d.store.Close(); err != nil {
			d.logf("close database: %v", err)
		}
	}
	d.releasePIDLock()
	if d.logger != nil {
		d.logger.Close()
	}
}

var errDaemonStopping = errors.New("the daemon is stopping; retry once it is back")

var errCallerGone = errors.New("the caller disconnected")

func peerClosed(conn net.Conn) <-chan struct{} {
	closed := make(chan struct{})
	goTransport(func() {
		_, _ = io.Copy(io.Discard, conn)
		close(closed)
	})
	return closed
}

func (d *Daemon) handlePTYExit(info ptybackend.ExitInfo) bool {
	release, held := d.life.Hold("handlePTYExit")
	if !held {
		d.logf("pty exit of %s during daemon stop is not an outcome; the next daemon recovers the session", info.ID)
		return false
	}
	defer release()
	defer pausepoint.At(pausepoint.PtyExitHandled)
	if d.exitOfSupersededRuntime(info) {
		d.logf("ignoring exit of a replaced runtime in terminal %s", info.ID)
		return false
	}
	pausepoint.At(pausepoint.PtyExitAccepted)
	adapterOwned := d.adapterTerminal(info.ID)
	d.terminalEvent(info.ID, harness.Exited{Code: info.ExitCode, Signal: info.Signal, Lifecycle: info.LifecycleID})
	if adapterOwned {
		d.forgetTerminalTitle(info.ID)
		return false
	}
	d.bindMonitorTerminals()
	owner, bound, shown := d.terminals().takeExiting(info.ID)
	sessionID := owner.session
	pausepoint.At(pausepoint.PtyExitOwnerResolved)
	if !bound {
		d.forgetTerminalTitle(info.ID)
	}
	if !shown {
		d.clearTerminalExitIntent(info.ID, terminalExitStop)
		d.logf("pty exit of terminal %s, which no session shows; removing its runtime", info.ID)
		if err := d.removeExitedPTYSession(info); err != nil {
			d.logf("pty backend remove on exit failed for %s: %v", info.ID, err)
		}
		return false
	}
	if d.queueExitDuringPluginLaunch(sessionID, info) {
		return false
	}
	if d.sessionMonitor(sessionID).SupersededExitDuringLaunch(info) {
		if activeRun := d.store.GetAgentDriverRun(sessionID); activeRun.RunID == info.LifecycleID {
			d.endRun(sessionID, harness.RunExited, &info.ExitCode, info.Signal)
		}
		return false
	}
	if info.LifecycleID != "" {
		activeRun := d.store.GetAgentDriverRun(sessionID)
		if activeRun.RunID != "" && activeRun.RunID != info.LifecycleID {
			d.logf("ignoring stale plugin PTY exit: session=%s exited_run=%s active_run=%s", sessionID, info.LifecycleID, activeRun.RunID)
			return false
		}
	}
	if !bound {
		d.endClosedSessionsRun(sessionID, owner, info)
		return true
	}
	ends := d.lockTerminalEnds(sessionID)
	if d.exitOfSupersededRuntime(info) {
		ends.unlock()
		d.logf("ignoring exit of a replaced runtime in terminal %s", info.ID)
		return false
	}
	stopped := d.consumeTerminalExitIntent(info.ID, terminalExitStop)
	if !ends.endTerminal(info.ID) {
		ends.unlock()
		d.logf("terminal %s exited; session %s runs on in its other terminals", info.ID, sessionID)
		return true
	}
	if info.RuntimeLost() && !stopped && d.lostRuntimeCanComeBack(sessionID) {
		ends.unlock()
		d.bringBackLostRuntime(sessionID, info)
		return true
	}
	monitor := d.sessionMonitor(sessionID)
	exit, held := monitor.HeldExit(info.LifecycleID)
	if !held {
		exit = d.holdExit(sessionID, info)
	}
	monitor.FenceInput()
	monitor.StopTranscriptWatchers()
	reason := harness.RunExited
	if stopped {
		reason = harness.RunKilled
	}
	d.endRun(sessionID, reason, &info.ExitCode, info.Signal)
	d.noteLaunchExited(sessionID, exit)
	if err := d.removeExitedPTYSession(info); err != nil {
		d.logf("pty backend remove on exit failed for %s: %v", info.ID, err)
	}
	ends.unlock()
	pausepoint.At(pausepoint.PtyExitRuntimeRemoved)
	exit.Held, exit.Stopped = false, stopped
	if monitor == nil || d.store.Get(sessionID) == nil {
		if owner.copied || d.copiedSession(sessionID) {
			return true
		}
		d.reactSessionExit(sessionID, exit)
		return true
	}
	d.reportExit(sessionID, exit)
	return true
}

func (d *Daemon) lostRuntimeCanComeBack(sessionID protocol.SessionID) bool {
	session := d.store.Get(sessionID)
	if session == nil || d.copiedSession(sessionID) || !d.canReviveSession(session) {
		return false
	}
	if session.Agent != protocol.AgentShellValue && !d.knowsHarness(string(session.Agent)) {
		return false
	}
	intent, _ := d.store.LaunchIntent(sessionID)
	return intent.Command == nil
}

func (d *Daemon) bringBackLostRuntime(sessionID protocol.SessionID, info ptybackend.ExitInfo) {
	monitor := d.sessionMonitor(sessionID)
	monitor.ResetInput()
	monitor.StopTranscriptWatchers()
	d.endRun(sessionID, harness.RunExited, &info.ExitCode, info.Signal)
	if err := d.removeExitedPTYSession(info); err != nil {
		d.logf("pty backend remove on lost runtime failed for %s: %v", info.ID, err)
	}
	if !d.serverOwns(sessionID) {
		d.applyState(sessionID, sessionmonitor.Change{State: string(protocol.SessionStateRecoverable), Cause: sessionmonitor.RuntimeLost{}})
		d.markSessionRecoverable(sessionID)
	}
	d.logf("terminal %s lost its runtime; bringing session %s back", info.ID, sessionID)
	cols, rows := 80, 24
	if size, sized := d.ptySizes.owned(protocol.TerminalID(info.ID)); sized {
		cols, rows = size.Cols, size.Rows
	}
	if err := d.reviveSession(sessionID, cols, rows); err != nil {
		d.logf("session %s lost its runtime and could not come back: %v", sessionID, err)
		monitor.FenceInput()
		d.reportExit(sessionID, d.exitOf(sessionID, info))
	}
}

func (d *Daemon) endClosedSessionsRun(sessionID protocol.SessionID, owner endingTerminal, info ptybackend.ExitInfo) {
	exit := d.exitOf(sessionID, info)
	exit.Stopped = d.consumeTerminalExitIntent(info.ID, terminalExitStop)
	if err := d.removeExitedPTYSession(info); err != nil {
		d.logf("pty backend remove on exit failed for %s: %v", info.ID, err)
	}
	reopened := d.store.Get(sessionID) != nil
	if reopened || owner.copied || d.copiedSession(sessionID) {
		return
	}
	d.announceRunExit(sessionID, exit)
}

func (d *Daemon) reactSessionExit(sessionID protocol.SessionID, exit sessionmonitor.Exit) {
	d.releaseExitedCrewBinding(sessionID)
	commandTerminal := d.announceRunExit(sessionID, exit)
	if commandTerminal {
		return
	}
	if exit.Code == 0 && exit.Signal == "" && !exit.Stopped {
		d.life.Go("closeNormallyExitedSession", func() { d.closeNormallyExitedSession(sessionID) })
	}
}

func (d *Daemon) announceRunExit(sessionID protocol.SessionID, exit sessionmonitor.Exit) (commandTerminal bool) {
	d.noteLaunchExited(sessionID, exit)
	commandTerminal = d.finishCommandTerminal(sessionID, exit)
	d.publishFact(FactSessionPTYExited, string(sessionID), ptyExit{
		Terminal: string(exit.Terminal),
		ExitCode: exit.Code,
		Signal:   exit.Signal,
	})
	d.sessionMonitor(sessionID).RecordExitPublished(exit)
	pausepoint.At(pausepoint.SessionExitObserved)
	d.broadcastSessionStateChanged(sessionID)
	return commandTerminal
}

func (d *Daemon) closeNormallyExitedSession(sessionID protocol.SessionID) {
	if d.sessionCloseError(sessionID) != nil {
		return
	}
	closing, err := d.beginSessionClose(sessionID, store.SessionClose{By: who.Session(sessionID).Actor(), Reason: "exited normally"}, nil)
	if err != nil {
		d.logf("closing normally exited session %s: %v", sessionID, err)
		return
	}
	d.finishSessionClose(sessionID, closing)
}

type ptyExit struct {
	Terminal string `json:"terminal,omitempty"`
	ExitCode int    `json:"exit_code"`
	Signal   string `json:"signal,omitempty"`
}

func (d *Daemon) projectSessionMessage(profileID string, sessionID protocol.SessionID, message any) {
	if d.wsHub == nil {
		return
	}
	if d.enrollmentStatus().IsOutpost() || d.isMoveCheckSession(sessionID) {
		d.wsHub.PublishToMatching(func(*wsClient) bool { return true }, message)
		return
	}
	d.wsHub.PublishToMatching(func(client *wsClient) bool {
		return client.machineLink || (profileID != "" && client.selectedProfile() == profileID)
	}, message)
}

func (d *Daemon) projectSessionPTYExited(ev bus.Event) {
	exit, ok := decodeFact[ptyExit](d, ev)
	if !ok {
		return
	}
	sessionID := protocol.SessionID(ev.Subject)
	terminal := exit.Terminal
	if terminal == "" {
		terminal = ev.Subject
	}
	event := &protocol.WebSocketEvent{
		Event:     protocol.EventSessionExited,
		ID:        protocol.Ptr(terminal),
		SessionID: protocol.Ptr(sessionID),
		ExitCode:  protocol.Ptr(exit.ExitCode),
	}
	if exit.Signal != "" {
		event.Signal = protocol.Ptr(exit.Signal)
	}
	d.projectSessionMessage(d.sessionProfileOwner(sessionID), sessionID, event)
}

func (d *Daemon) removePTYSession(terminal harness.TerminalID) error {
	d.forgetAdapterTerminal(terminal)
	return d.removeRetrying(terminal, func(ctx context.Context) error { return d.removeTerminalRuntime(ctx, terminal) })
}

func (d *Daemon) removeExitedPTYSession(info ptybackend.ExitInfo) error {
	return d.removeRetrying(info.ID, func(ctx context.Context) error { return d.removeExitedRuntime(ctx, info.ID, info.LifecycleID) })
}

func (d *Daemon) removeRetrying(terminal harness.TerminalID, remove func(context.Context) error) error {
	if d.ptyBackend == nil {
		return nil
	}
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	err := remove(ctx)
	if err == nil || errors.Is(err, pty.ErrSessionNotFound) || errors.Is(err, os.ErrNotExist) {
		return nil
	}
	d.life.Go("removePTYSession", func() {
		backoff := 250 * time.Millisecond
		for i := 0; i < 4; i++ {
			select {
			case <-time.After(backoff):
			case <-d.life.Done():
				return
			}
			ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
			retryErr := remove(ctx)
			cancel()
			if retryErr == nil || errors.Is(retryErr, pty.ErrSessionNotFound) || errors.Is(retryErr, os.ErrNotExist) {
				return
			}
			backoff *= 2
		}
		d.logf("pty backend remove still failing after retries for %s: %v", terminal, err)
	})
	return err
}

type sessionTeardown struct {
	session       *protocol.Session
	terminals     []harness.TerminalID
	driverRun     store.AgentDriverReportCursor
	lifecycleLock *sessionLifecycleLease
}

func (t *sessionTeardown) releaseLifecycle() {
	if t == nil || t.lifecycleLock == nil {
		return
	}
	t.lifecycleLock.unlock()
}

func (d *Daemon) terminateSession(sessionID protocol.SessionID, sig syscall.Signal) {
	if err := d.terminateSessionChecked(sessionID, sig); err != nil {
		d.logf("session teardown failed for %s: requested=%s error=%v", sessionID, signalName(sig), err)
		d.sessionMonitor(sessionID).MarkForcedStop()
		if d.store != nil {
			if markErr := d.store.MarkSessionIntentionalClose(sessionID, time.Now()); markErr != nil {
				d.logf("session teardown intent failed for %s: %v", sessionID, markErr)
			}
		}
		d.sessionMonitor(sessionID).StopTranscriptWatchers()
		if d.ptyBackend != nil {
			for _, terminal := range d.terminalsOf(sessionID) {
				_ = d.removeTerminalRuntime(context.Background(), terminal)
			}
		}
	}
}

func (d *Daemon) markSessionTerminationIntent(sessionID protocol.SessionID) error {
	if err := d.requireLiveSessionHost(sessionID); err != nil {
		return err
	}
	d.sessionMonitor(sessionID).MarkForcedStop()
	if d.store != nil {
		if err := d.store.MarkSessionIntentionalClose(sessionID, time.Now()); err != nil {
			return err
		}
	}
	return nil
}

func (d *Daemon) terminateSessionChecked(sessionID protocol.SessionID, sig syscall.Signal) error {
	if err := d.markSessionTerminationIntent(sessionID); err != nil {
		return err
	}
	if err := d.terminateSessionRuntimeChecked(sessionID, d.terminalsOf(sessionID), sig); err != nil {
		d.sessionMonitor(sessionID).ClearForcedStop()
		if d.store != nil {
			d.store.ClearSessionIntentionalClose(sessionID)
		}
		return err
	}
	d.endRun(sessionID, harness.RunKilled, nil, signalName(sig))
	return nil
}

func (d *Daemon) terminateSessionRuntimeChecked(sessionID protocol.SessionID, terminals []harness.TerminalID, sig syscall.Signal) error {
	if d.ptyBackend == nil {
		d.sessionMonitor(sessionID).StopTranscriptWatchers()
		return nil
	}
	for _, terminal := range terminals {
		_, err := Call[struct{}](context.Background(), d.router(), protocol.TerminalKillMessage{Cmd: protocol.CmdTerminalKill, TerminalID: terminal, Signal: signalName(sig), EndingSessionID: protocol.Ptr(sessionID)})
		if err != nil && !errors.Is(err, pty.ErrSessionNotFound) {
			return fmt.Errorf("kill terminal %s: %w", terminal, err)
		}
	}
	d.sessionMonitor(sessionID).StopTranscriptWatchers()
	for _, terminal := range terminals {
		if err := d.removeTerminalRuntime(context.Background(), terminal); err != nil && !errors.Is(err, pty.ErrSessionNotFound) && !errors.Is(err, os.ErrNotExist) {
			return fmt.Errorf("remove terminal %s: %w", terminal, err)
		}
	}
	return nil
}

func (d *Daemon) prepareSessionTeardown(sessionID protocol.SessionID) (*sessionTeardown, error) {
	lifecycleLock, err := d.acquireSessionTeardownLock(sessionID)
	if err != nil {
		return nil, err
	}
	return d.prepareSessionTeardownLocked(sessionID, lifecycleLock)
}

func (d *Daemon) prepareSessionTeardownLocked(sessionID protocol.SessionID, lifecycleLock *sessionLifecycleLease) (*sessionTeardown, error) {
	if err := d.requireLiveSessionHost(sessionID); err != nil {
		lifecycleLock.unlock()
		return nil, err
	}
	session := d.store.Get(sessionID)
	if session != nil {
		if _, err := d.captureGardenSessionSnapshot(session); err != nil {
			d.logf("garden: preserving execution %s before session removal: %v", sessionID, err)
		}
	}
	var prepared protocol.AgentLaunchCloseResult
	if session != nil && session.Agent == protocol.AgentShellValue {
		d.sessionMonitor(sessionID).MarkForcedStop()
	}
	if session != nil && session.Agent != protocol.AgentShellValue && d.unreachableSessionHost(sessionID) == "" {
		var err error
		prepared, err = d.agentCloseCall(protocol.AgentLaunchCloseMessage{SessionID: sessionID, Phase: "prepare"})
		if err != nil {
			lifecycleLock.unlock()
			return nil, err
		}
	}
	var retired sessionmonitor.RunRecord
	if prepared.Driver != nil {
		if err := json.Unmarshal([]byte(*prepared.Driver), &retired); err != nil {
			lifecycleLock.unlock()
			return nil, err
		}
	}
	driverRun, err := d.store.PrepareSessionTeardown(sessionID, d.primaryTerminal(sessionID), store.AgentDriverReportCursor{PluginName: retired.Owner, RunID: retired.ID, Seq: retired.Sequence, Route: retired.Route}, time.Now())
	if err != nil {
		_, _ = d.agentCloseCall(protocol.AgentLaunchCloseMessage{SessionID: sessionID, Phase: "cancel", Driver: prepared.Driver})
		lifecycleLock.unlock()
		return nil, err
	}
	pausepoint.At(pausepoint.SessionTeardownPrepared)
	return &sessionTeardown{session: session, terminals: d.terminalsOf(sessionID), driverRun: driverRun, lifecycleLock: lifecycleLock}, nil
}

func (d *Daemon) commitSessionUnregister(sessionID protocol.SessionID, closed store.SessionClose) error {
	return d.closeSession(sessionID, closed)
}

func (d *Daemon) cancelSessionTeardown(sessionID protocol.SessionID, teardown *sessionTeardown) {
	defer teardown.releaseLifecycle()
	var session *protocol.Session
	if pid, err := d.store.SessionProfileID(sessionID); err == nil {
		session = d.profileStore(pid).GetSession(sessionID)
	}
	if session != nil && session.Agent == protocol.AgentShellValue {
		d.sessionMonitor(sessionID).ClearForcedStop()
	} else {
		run := teardown.driverRun
		raw, _ := json.Marshal(sessionmonitor.RunRecord{Owner: run.PluginName, ID: run.RunID, Sequence: run.Seq, Route: run.Route})
		if _, err := d.agentCloseCall(protocol.AgentLaunchCloseMessage{SessionID: sessionID, Phase: "cancel", Driver: protocol.Ptr(string(raw))}); err != nil {
			d.logf("cancel machine teardown: %v", err)
		}
	}
	if err := d.store.CancelSessionTeardown(sessionID); err != nil {
		d.logf("cancel session teardown failed for %s: %v", sessionID, err)
	}
}

func (d *Daemon) resumeSessionTeardown(sessionID protocol.SessionID) *sessionTeardown {
	lifecycleLock := d.lockSessionLifecycle(sessionID)
	if d.sessionTeardownInFlight(sessionID) {
		lifecycleLock.unlock()
		return nil
	}
	driverRun, found, err := d.store.PrepareExistingSessionTeardown(sessionID, time.Now())
	if err != nil {
		lifecycleLock.unlock()
		d.logf("session teardown recovery failed for %s: %v", sessionID, err)
		return nil
	}
	if !found {
		lifecycleLock.unlock()
		return nil
	}
	session := d.store.Get(sessionID)
	terminals := d.terminalsOf(sessionID)
	if err := d.closeSession(sessionID, store.SessionClose{By: who.Attn()}); err != nil {
		lifecycleLock.unlock()
		d.logf("session teardown recovery close failed for %s: %v", sessionID, err)
		return nil
	}
	return &sessionTeardown{session: session, terminals: terminals, driverRun: driverRun, lifecycleLock: lifecycleLock}
}

func (d *Daemon) notifyPreparedPluginDriverSessionClosed(sessionID protocol.SessionID, teardown *sessionTeardown, sig syscall.Signal) bool {
	run := teardown.driverRun
	if run.RunID == "" {
		return true
	}
	crashpoint.At("session-close-before-driver-notification")
	claimed, err := d.store.ClaimSessionTeardownDriverRun(sessionID, run.RunID)
	if err != nil {
		d.logf("plugin session close claim failed: session=%s run=%s error=%v", sessionID, run.RunID, err)
		return false
	}
	if claimed {
		if run.TerminalID != "" {
			raw, _ := json.Marshal(sessionmonitor.RunRecord{Owner: run.PluginName, ID: run.RunID, Sequence: run.Seq, Route: run.Route})
			if _, err := d.agentCloseCall(protocol.AgentLaunchCloseMessage{SessionID: sessionID, Phase: "notify", Agent: protocol.Ptr(d.closedAgent(sessionID, teardown)), TerminalID: protocol.Ptr(run.TerminalID), Driver: protocol.Ptr(string(raw)), Signal: protocol.Ptr(signalName(sig))}); err != nil {
				d.logf("notify machine teardown: %v", err)
				return false
			}
		} else {
			d.logf("plugin session close: legacy teardown has no terminal: session=%s run=%s", sessionID, run.RunID)
		}
	}
	return true
}

func (d *Daemon) closedAgent(sessionID protocol.SessionID, teardown *sessionTeardown) string {
	if teardown.session != nil {
		return teardown.session.Agent
	}
	if entry := d.store.SessionLedgerEntry(sessionID); entry != nil {
		return entry.Agent
	}
	return ""
}

func (d *Daemon) terminateSessionAsync(sessionID protocol.SessionID, sig syscall.Signal, teardown *sessionTeardown) <-chan struct{} {
	done, already, finishTeardown, err := d.sessionLifecycles.beginClosing(sessionID)
	if err != nil {
		d.logf("session teardown begin closing %s: %v", sessionID, err)
		teardown.releaseLifecycle()
		closed := make(chan struct{})
		close(closed)
		return closed
	}
	if already {
		teardown.releaseLifecycle()
		return done
	}
	teardown.releaseLifecycle()

	terminate := func() {
		defer func() {
			finishTeardown()
			pausepoint.At(pausepoint.SessionTeardownFinished)
		}()
		crashpoint.At(crashBeforeTeardownKill)
		pausepoint.At(pausepoint.SessionTeardownKilling)
		if teardown == nil {
			d.terminateSession(sessionID, sig)
			return
		}
		if err := d.terminateSessionRuntimeChecked(sessionID, teardown.terminals, sig); err != nil {
			d.logf("session teardown failed for %s: requested=%s error=%v", sessionID, signalName(sig), err)
			for _, terminal := range teardown.terminals {
				_ = d.removePTYSession(terminal)
			}
			return
		}
		if d.notifyPreparedPluginDriverSessionClosed(sessionID, teardown, sig) {
			d.store.ClearSessionIntentionalClose(sessionID)
		}
	}
	if !d.life.Go("terminateSessionAsync", terminate) {
		terminate()
	}
	if teardown != nil && teardown.session != nil && d.lifetime(sessionID) == harness.InServer {
		agent, profile := teardown.session.Agent, teardown.session.ProfileID
		d.life.Go("linkReleasedAfterClose", func() {
			<-done
			d.released(agent, profile)
		})
	}
	return done
}

func (d *Daemon) closeSession(sessionID protocol.SessionID, closed store.SessionClose) error {
	if d.unreachableSessionHost(sessionID) != "" {
		_, err := d.closeSessionRecord(sessionID, closed)
		return err
	}
	if session := d.store.Get(sessionID); session != nil && session.Agent == protocol.AgentShellValue {
		_, err := d.closeSessionRecord(sessionID, closed)
		return err
	}
	if err := d.drainAgentBeforeClose(sessionID); err != nil {
		return err
	}
	session := d.store.Get(sessionID)
	inServer := d.lifetime(sessionID) == harness.InServer
	var endRelease func()
	if inServer && session != nil {
		endRelease = d.beginSessionRelease(sessionID)
	}
	closure, err := d.closeSessionRecord(sessionID, closed)
	if err != nil {
		if endRelease != nil {
			endRelease()
		}
		return err
	}
	var closeCopy []protocol.CopyRow
	if session != nil && d.sessionHost(sessionID) != "" {
		if rows, err := d.store.SessionCopy(sessionID); err == nil {
			closeCopy = rows
		} else {
			d.logf("build close copy for %s: %v", sessionID, err)
		}
	}
	if _, err := d.agentCloseCall(protocol.AgentLaunchCloseMessage{SessionID: sessionID, Phase: "committed", Copy: closeCopy}); err != nil {
		d.logf("machine close: %v", err)
	}
	if endRelease != nil {
		profile, released := session.ProfileID, closure.ReleasedConversation
		if !d.life.Go("linkAfterSessionClose", func() {
			defer endRelease()
			pausepoint.At(pausepoint.SessionCloseReleasing)
			lifecycle := d.lockSessionLifecycle(sessionID)
			defer lifecycle.unlock()
			if len(d.store.OpenSessionsHoldingOnHost(d.machineOnWire(session.Host).ID(), released)) > 0 {
				released = ""
			}
			if _, err := d.agentCloseCall(protocol.AgentLaunchCloseMessage{SessionID: sessionID, Phase: "released", Agent: protocol.Ptr(session.Agent), Kind: protocol.Ptr(session.Kind), Profile: protocol.Ptr(profile), Conversation: protocol.Ptr(released)}); err != nil {
				d.logf("machine close release: %v", err)
			}
			endRelease()
			pausepoint.At(pausepoint.SessionCloseReleased)
		}) {
			endRelease()
		}
	}
	return nil
}

func (d *Daemon) closeSessionRecord(sessionID protocol.SessionID, closed store.SessionClose) (store.SessionClosure, error) {
	closed.BotRemoved = FactBotChanged
	if session := d.store.Get(sessionID); session != nil && session.Agent == protocol.AgentShellValue {
		d.decorateSessionWithTitle(session)
		closed.FallbackLabel = protocol.Deref(session.Title)
		if closed.FallbackLabel == "" {
			closed.FallbackLabel = store.DefaultSessionLabel(session.Directory, sessionID)
		}
	}
	return d.recordSessionClose(sessionID, d.store.Get(sessionID), func() (store.SessionClosure, error) {
		return d.store.CloseSession(sessionID, closed, time.Now(), FactAskClosed)
	})
}

func (d *Daemon) recordSessionClose(sessionID protocol.SessionID, closing *protocol.Session, commit func() (store.SessionClosure, error)) (store.SessionClosure, error) {
	terminals := d.terminalsOf(sessionID)
	defer d.announceUnplacement(sessionID)()
	if session := d.store.Get(sessionID); session != nil {
		if _, err := d.captureGardenSessionSnapshot(session); err != nil {
			d.logf("garden: preserving execution %s before closing it: %v", sessionID, err)
		}
	}
	d.kickInboxAfterCommit(who.ToSession(sessionID))
	d.clearSnoozeState(sessionID)
	closure, err := commit()
	if err != nil {
		d.logf("close session %s: %v", sessionID, err)
		return store.SessionClosure{}, err
	}
	d.forkOffers.end(sessionID)
	unregistered := d.sessionForBroadcast(closing)
	if _, pending := d.sessionMonitor(sessionID).PendingConversation(); !pending {
		d.forgetMonitor(sessionID)
	}
	d.announceClosedAsks(closure.Asks)
	if closure.Recorded {
		for _, terminal := range terminals {
			d.forgetTerminalTitle(terminal)
		}
		profileID := ""
		if closing != nil {
			profileID = closing.ProfileID
		}
		d.queueConversationKeepFor(profileID)
		d.invalidateGardenSeedParties("session close")
		if entry := d.store.SessionLedgerEntry(sessionID); entry != nil {
			d.decorateLedgerEntryWithUsage(entry)
			d.publishFact(FactSessionClosed, string(sessionID), entry)
		}
	}
	if unregistered != nil {
		d.publishFact(FactSessionUnregistered, string(sessionID), unregistered)
	}
	d.releaseCrewBindingIfSession(sessionID)
	d.closeSessionSurfaces(sessionID)
	return closure, nil
}

func (d *Daemon) removeReapedSession(sessionID protocol.SessionID) {
	terminals := d.terminalsOf(sessionID)
	defer d.announceUnplacement(sessionID)()
	if session := d.store.Get(sessionID); session != nil {
		if _, err := d.captureGardenSessionExecution(session); err != nil {
			d.logf("garden: preserving execution %s before reaping: %v", sessionID, err)
		}
	}
	d.kickInboxAfterCommit(who.ToSession(sessionID))
	d.clearSnoozeState(sessionID)
	d.forkOffers.end(sessionID)
	d.sessionMonitor(sessionID).FenceInput()
	closedAsks := d.store.Remove(sessionID, FactAskClosed)
	for _, terminal := range terminals {
		d.forgetTerminalTitle(terminal)
	}
	d.forgetMonitor(sessionID)
	d.markSessionClosed(sessionID)
	d.announceClosedAsks(closedAsks)
	d.releaseCrewBindingIfSession(sessionID)
	d.closeSessionSurfaces(sessionID)
}

func (d *Daemon) handlePTYState(terminal harness.TerminalID, obs pty.Observation) {
	sessionID, shown := d.shownIn(terminal)
	if !shown {
		return
	}
	state := obs.Claim
	origin := sessionmonitor.Origin{Source: string(obs.Source), Detail: obs.Detail, ObservedAt: obs.At}
	monitor := d.monitorInTerminal(terminal, sessionID)
	evidenceChanged := monitor.RecordPTY(obs)
	if obs.Source == pty.SourceProgramStatus && obs.Claim == pty.ProgramWorking {
		d.terminalEvent(terminal, harness.Working{Session: sessionID})
	}
	if obs.Source == pty.SourceProgramStatus && (obs.Claim == pty.ProgramDone || obs.Claim == pty.ProgramIdle) {
		pausepoint.At(pausepoint.ProgramSettledRecorded)
	}
	if !obs.Source.ClaimsProtocolState() {
		if evidenceChanged {
			d.traceStateEvidence(sessionID, origin, state)
		}
		return
	}
	session := d.store.Get(sessionID)
	if session == nil {
		d.traceStateVeto(sessionID, origin, state, "session_not_found")
		return
	}
	if d.harnessOwnsState(sessionID) {
		d.traceStateVeto(sessionID, origin, state, "link_owns_state")
		return
	}
	if session.State != protocol.SessionStateLaunching {
		reason := "resolver_owned"
		if d.store.GetAgentDriverRun(sessionID).RunID != "" {
			reason = "plugin_driver_not_registered"
		}
		d.traceStateVeto(sessionID, origin, state, reason)
		return
	}
	agent := session.Agent
	if d.signalsOf(agent, session.Kind).TurnStarts == harness.TurnStartsReported {
		d.traceStateVeto(sessionID, origin, state, "harness_reports_its_own_start")
		return
	}
	d.logf(
		"pty state update: session=%s agent=%s state=%s source=%s detail=%q observed_at=%s",
		sessionID, agent, state, obs.Source, obs.Detail, obs.At.Format(time.RFC3339Nano),
	)
	d.applyState(sessionID, sessionmonitor.Change{
		State:  state,
		Cause:  sessionmonitor.LiveSignal{},
		Origin: origin,
	})
}

func setNoStoreHeaders(header http.Header) {
	header.Set("Cache-Control", "no-store, max-age=0")
	header.Set("Pragma", "no-cache")
	header.Set("Expires", "0")
}

func (d *Daemon) initHTTPServer() {
	mux := http.NewServeMux()
	mux.HandleFunc("/ws", d.handleWS)
	mux.HandleFunc(machineWSPath, d.handleWS)
	mux.HandleFunc("/health", d.handleHealth)
	mux.HandleFunc("/agents", d.handleAgents)
	mux.Handle("/mcp", d.agentToolsHandler())
	mux.HandleFunc("/favicon.ico", func(w http.ResponseWriter, _ *http.Request) {
		setNoStoreHeaders(w.Header())
		w.WriteHeader(http.StatusNoContent)
	})
	d.httpHandler = d.refuseRebindableHosts(d.artifactHosts(mux))

	d.httpServer = &http.Server{
		Addr:        net.JoinHostPort(config.WSBindAddress(), config.WSPort()),
		Handler:     d.httpHandler,
		ConnContext: withRawConn,
	}
}

func (d *Daemon) listenHTTP() error {
	if d.httpListener != nil {
		return nil
	}
	addr := d.httpServer.Addr
	var listener net.Listener
	var err error
	if rawFD := d.harnessWSListenerFD; rawFD != "" {
		if listener, err = harnessListener("ATTN_HARNESS_WS_LISTENER_FD", rawFD); err != nil {
			return err
		}
		if listener.Addr().String() != addr {
			_ = listener.Close()
			return fmt.Errorf("harness WebSocket listener is %s, want %s", listener.Addr(), addr)
		}
	} else {
		listener, err = net.Listen("tcp", addr)
	}
	if err != nil {
		return wsBindError(addr, err)
	}
	d.httpListener = listener
	return nil
}

func wsBindError(addr string, err error) error {
	instance := config.Instance()
	label := config.InstanceLabel()
	_, port, _ := net.SplitHostPort(addr)
	if holders := config.InstancesHoldingWSPort(port, instance); len(holders) > 0 {
		return fmt.Errorf(
			"refusing to start: cannot bind the WebSocket address %s for instance %q: %w. "+
				"Port %s is also used by attn instance: %s. "+
				"Each instance keeps its port in ws-port in its data dir. "+
				"Run `attn instance claim-port --instance <name>` for whichever of this instance or those has no ws-port yet, then reinstall its app. "+
				"Or stop the other instance",
			addr, label, err, port, strings.Join(holders, ", "),
		)
	}
	return fmt.Errorf(
		"refusing to start: cannot bind the WebSocket address %s for instance %q: %w. "+
			"No other attn instance on this machine uses that port, so the usual owner is a daemon for the same instance running somewhere else — "+
			"notably on a VM whose listener OrbStack forwards onto host localhost while the host port is free. "+
			"Starting anyway would leave this daemon split-brained: the app routes by WebSocket port and would attach to the foreign listener, "+
			"the CLI routes by the unix socket and would talk to this process, and every command sent from the app would silently miss these sessions. "+
			"Free %s (stop whatever holds it, including a forwarding VM) or run this daemon under another instance with ATTN_INSTANCE",
		addr, label, err, addr,
	)
}

func (d *Daemon) runHTTPServer(listener net.Listener) {
	d.logf("WebSocket server starting on ws://%s/ws", d.httpServer.Addr)
	if err := d.httpServer.Serve(listener); err != nil && !errors.Is(err, http.ErrServerClosed) {
		d.logf("HTTP server error: %v", err)
	}
}

func (d *Daemon) maybeStartDiagServer() {
	addr, enabled := config.PprofAddr()
	if !enabled {
		return
	}
	srv, err := d.startDiagServer(addr)
	if err != nil {
		d.logf("diagnostics endpoint failed to start on %s: %v", addr, err)
		return
	}
	d.diagServer = srv
	d.logf("diagnostics endpoint listening on http://%s/ (pprof + /debug/vars)", srv.Addr())
}

func harnessListener(env, rawFD string) (net.Listener, error) {
	if os.Getenv("ATTN_HARNESS_DATA_DIR") == "" {
		return nil, fmt.Errorf("%s requires ATTN_HARNESS_DATA_DIR", env)
	}
	fd, err := strconv.Atoi(rawFD)
	if err != nil {
		return nil, fmt.Errorf("invalid %s %q: %w", env, rawFD, err)
	}
	file := os.NewFile(uintptr(fd), env)
	defer file.Close()
	return net.FileListener(file)
}

func (d *Daemon) startDiagServer(addr string) (*diag.Server, error) {
	if d.diagListener == nil && d.harnessDiagListenerFD != "" {
		listener, err := harnessListener("ATTN_HARNESS_DIAG_LISTENER_FD", d.harnessDiagListenerFD)
		if err != nil {
			return nil, err
		}
		d.diagListener = listener
	}
	if d.diagListener == nil {
		return diag.Start(addr, d.diagStats)
	}
	if got := d.diagListener.Addr().String(); got != addr {
		_ = d.diagListener.Close()
		return nil, fmt.Errorf("diagnostics listener is %s, want %s", got, addr)
	}
	return diag.Serve(d.diagListener, d.diagStats), nil
}

func (d *Daemon) diagStats() diag.Stats {
	stats := diag.Stats{WSAddr: d.httpListener.Addr().String(), PtyBackend: "shared", DocSubscriptions: d.documentSubscriptionCount(), LiveDocs: d.liveDocCount()}
	ctx := context.Background()
	stats.Sessions = len(d.ptyBackend.TerminalIDs(ctx))
	if wp, ok := d.ptyBackend.(ptybackend.WorkerProcessProvider); ok {
		stats.WorkerPIDs = wp.WorkerPIDs(ctx)
	}
	return stats
}

func (d *Daemon) log(msg string) {
	if d.logger != nil {
		d.logger.Info(msg)
	}
}

func (d *Daemon) logf(format string, args ...interface{}) {
	if d.logger != nil {
		d.logger.Infof(format, args...)
	}
}

func shouldProbeSharedHost() bool {
	raw := strings.TrimSpace(strings.ToLower(os.Getenv("ATTN_PTY_SKIP_STARTUP_PROBE")))
	switch raw {
	case "1", "true", "yes", "on":
		return false
	default:
		return true
	}
}

const gitHubHostsTimer stepclock.Name = "daemon-github-hosts"

func (d *Daemon) refreshGitHubHostsLoop() {
	d.every(gitHubHostsTimer, 5*time.Minute, func() {
		if !d.runsHomeRole() {
			return
		}
		if err := d.refreshGitHubHosts(); err != nil {
			d.logf("GitHub host refresh failed: %v", err)
		}
		d.recoverAutomations()
	})
}

func ghVersionWarning(err error) (string, string) {
	if errors.Is(err, exec.ErrNotFound) {
		return warnGHNotInstalled, "GitHub CLI not installed. PR monitoring disabled. " + github.InstallHint()
	}
	var tooOld *github.VersionTooOldError
	if errors.As(err, &tooOld) {
		return warnGHVersionTooOld, "GitHub CLI v" + tooOld.Have + " needs upgrade to v" + tooOld.Want + "+ for PR monitoring. " + github.UpgradeHint()
	}
	return warnGHVersionTooOld, "GitHub CLI needs upgrade to v2.81.0+ for PR monitoring. " + github.UpgradeHint()
}

func (d *Daemon) checkGitHubCLI() bool {
	if mockGitHubURL() != "" || gitHubPollingOffReason() != "" {
		return true
	}
	if err := github.RequireGHVersion("2.81.0"); err != nil {
		code, message := ghVersionWarning(err)
		d.logf("gh CLI unavailable (need 2.81.0+): %v", err)
		d.addWarning(code, message)
		return false
	}
	return true
}

func (d *Daemon) refreshGitHubHosts() error {
	return d.discoverGitHubHosts(d.checkGitHubCLI())
}

func (d *Daemon) discoverGitHubHosts(cliUsable bool) error {
	if d.ghRegistry == nil {
		d.ghRegistry = github.NewClientRegistry()
	}
	hostsBefore := d.gitHubHosts()

	if mockURL := mockGitHubURL(); mockURL != "" {
		if err := d.registerMockClient(mockURL); err != nil {
			d.logf("Mock GitHub client not available: %v", err)
		} else if d.runsHomeRole() {
			d.forgetPRsOfHostsOtherThan(d.gitHubHosts())
		}
		d.broadcastGitHubHosts(hostsBefore)
		return nil
	}

	if reason := gitHubPollingOffReason(); reason != "" {
		if !d.gitHubPollingOffLogged {
			d.gitHubPollingOffLogged = true
			d.logf("%s", reason)
		}
		for _, host := range d.ghRegistry.Hosts() {
			d.ghRegistry.Remove(host)
		}
		d.broadcastGitHubHosts(hostsBefore)
		return nil
	}

	if !cliUsable {
		return nil
	}
	pausepoint.At(pausepoint.DaemonGitHubHostDiscovery)

	hosts, err := github.DiscoverHosts(d.life.Context())
	if err != nil {
		d.logf("GitHub host discovery failed: %v", err)
		return nil
	}

	discovered := make(map[string]bool)
	var reported []string
	for _, hostInfo := range hosts {
		if hostInfo.Host == "" {
			continue
		}
		reported = append(reported, hostInfo.Host)
		if !hostInfo.Usable {
			d.logf("GitHub host %s is signed in but gh reports it unusable", hostInfo.Host)
			continue
		}
		token, err := github.GetTokenForHost(d.life.Context(), hostInfo.Host)
		if err != nil {
			d.logf("GitHub token fetch failed for %s: %v", hostInfo.Host, err)
			continue
		}
		if err := d.registerGitHubClient(hostInfo.Host, hostInfo.APIURL, token); err != nil {
			d.logf("GitHub client create failed for %s: %v", hostInfo.Host, err)
			continue
		}
		discovered[hostInfo.Host] = true
		pausepoint.At(pausepoint.DaemonGitHubHostRegistered)
	}
	if d.stopping() {
		return nil
	}

	allowed := make(map[string]bool)
	for host := range discovered {
		allowed[host] = true
	}
	for _, host := range d.ghRegistry.Hosts() {
		if !allowed[host] {
			d.ghRegistry.Remove(host)
		}
	}
	if len(reported) > 0 && d.runsHomeRole() {
		d.forgetPRsOfHostsOtherThan(reported)
	}

	d.broadcastGitHubHosts(hostsBefore)
	return nil
}

func (d *Daemon) forgetPRsOfHostsOtherThan(hosts []string) {
	kept := make(map[string]bool, len(hosts))
	for _, host := range hosts {
		kept[host] = true
	}
	d.life.Do("forgetPRsOfHostsOtherThan", func() {
		forgotten, err := d.store.ForgetPRsOfHostsOtherThan(kept)
		if err != nil {
			d.logf("Forgetting pull requests of signed-out GitHub hosts: %v", err)
			return
		}
		facts := make([]bus.Event, len(forgotten))
		for i, id := range forgotten {
			facts[i] = bus.Event{Name: FactPRDisappeared, Subject: id}
		}
		d.publishFacts(facts)
	})
}

func (d *Daemon) registerGitHubClient(host, apiURL, token string) error {
	if err := d.ghRegistry.Ensure(d.life.Context(), d.logf, host, apiURL, token); err != nil {
		return err
	}
	if d.runsHomeRole() {
		d.store.RememberGitHubHost(host)
	}
	return nil
}

func (d *Daemon) gitHubHosts() []string {
	if d.ghRegistry == nil {
		return nil
	}
	return d.ghRegistry.Hosts()
}

func (d *Daemon) broadcastGitHubHosts(before []string) {
	previous := make(map[string]struct{}, len(before))
	for _, host := range before {
		previous[host] = struct{}{}
	}
	current := d.gitHubHosts()
	currentSet := make(map[string]struct{}, len(current))
	for _, host := range current {
		currentSet[host] = struct{}{}
	}

	var facts []bus.Event
	for _, host := range current {
		if _, had := previous[host]; !had {
			facts = append(facts, bus.Event{Name: FactGitHubHostAdded, Subject: host})
		}
	}
	for _, host := range before {
		if _, still := currentSet[host]; !still {
			facts = append(facts, bus.Event{Name: FactGitHubHostRemoved, Subject: host})
		}
	}
	d.publishFacts(facts)
}

func (d *Daemon) projectGitHubHostsUpdated() {
	d.projectSnapshot(snapshotGHHosts, func() {
		d.wsHub.PublishGlobal(d.gitHubHostsUpdatedMessage())
	})
}

func (d *Daemon) gitHubHostsUpdatedMessage() *protocol.GitHubHostsUpdatedMessage {
	return &protocol.GitHubHostsUpdatedMessage{
		Event:                  protocol.EventGitHubHostsUpdated,
		GithubHosts:            d.gitHubHosts(),
		GithubPollingOffReason: gitHubPollingOffReasonField(),
	}
}

func (d *Daemon) registerMockClient(mockURL string) error {
	token := strings.TrimSpace(os.Getenv("ATTN_MOCK_GH_TOKEN"))
	if token == "" {
		return fmt.Errorf("ATTN_MOCK_GH_TOKEN not set")
	}

	host := strings.TrimSpace(os.Getenv("ATTN_MOCK_GH_HOST"))
	if host == "" {
		host = hostFromURL(mockURL)
	}
	if host == "" {
		host = "mock.github.local"
	}

	for _, existing := range d.ghRegistry.Hosts() {
		if existing != host {
			d.ghRegistry.Remove(existing)
		}
	}
	if err := d.registerGitHubClient(host, mockURL, token); err != nil {
		return err
	}
	d.logf("Mock GitHub client registered for %s (%s)", host, mockURL)
	return nil
}

func hostFromURL(raw string) string {
	parsed, err := url.Parse(raw)
	if err != nil {
		return ""
	}
	return parsed.Hostname()
}

func (d *Daemon) githubAvailable() bool {
	if d.ghRegistry == nil {
		return false
	}
	return len(d.ghRegistry.Hosts()) > 0
}

func (d *Daemon) clientForPRID(id string) (*github.Client, string, int, string, error) {
	host, repo, number, err := protocol.ParsePRID(id)
	if err != nil {
		return nil, "", 0, "", err
	}
	if d.ghRegistry == nil {
		return nil, "", 0, "", fmt.Errorf("GitHub client not available")
	}
	client, ok := d.ghRegistry.Get(host)
	if !ok {
		return nil, "", 0, "", fmt.Errorf("no client for host %s", host)
	}
	return client, repo, number, host, nil
}

func (d *Daemon) acquirePIDLock() error {
	f, err := os.OpenFile(d.pidPath, os.O_RDWR|os.O_CREATE, 0644)
	if err != nil {
		return fmt.Errorf("open PID file: %w", err)
	}

	if err := syscall.Flock(int(f.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		namedPID := "unknown"
		if data, readErr := os.ReadFile(d.pidPath); readErr == nil {
			if pid := strings.TrimSpace(string(data)); pid != "" {
				namedPID = pid
			}
		}
		if d.startedByHomeUnit {
			if err := d.awaitRunningDaemonExit(f, namedPID); err != nil {
				f.Close()
				return err
			}
		} else if !namesGoneProcess(namedPID) {
			f.Close()
			return fmt.Errorf("%w (pid %s)", ErrAlreadyRunning, namedPID)
		} else if err := d.awaitPIDLockRelease(f); err != nil {
			return fmt.Errorf("%w: pid %s is gone, but something else held %s for %s: %v", ErrAlreadyRunning, namedPID, d.pidPath, PIDLockReleaseTripwire, err)
		}
	}

	f.Truncate(0)
	f.Seek(0, 0)
	pid := os.Getpid()
	if _, err := f.WriteString(strconv.Itoa(pid)); err != nil {
		f.Close()
		return fmt.Errorf("write PID: %w", err)
	}
	f.Sync()

	d.pidFile = f
	d.logf("Acquired PID lock (PID %d, file %s)", pid, d.pidPath)

	return nil
}

func (d *Daemon) awaitRunningDaemonExit(f *os.File, namedPID string) error {
	fmt.Fprintf(os.Stderr, "attn daemon: waiting for the running daemon (pid %s) to exit\n", namedPID)
	d.logf("home unit: waiting for the running daemon (pid %s) to exit", namedPID)
	for {
		err := syscall.Flock(int(f.Fd()), syscall.LOCK_EX)
		if !errors.Is(err, syscall.EINTR) {
			return err
		}
	}
}

func namesGoneProcess(namedPID string) bool {
	pid, err := strconv.Atoi(namedPID)
	return err == nil && pid > 0 && errors.Is(syscall.Kill(pid, 0), syscall.ESRCH)
}

func (d *Daemon) awaitPIDLockRelease(f *os.File) error {
	began := time.Now()
	released := make(chan error, 1)
	d.life.Go("awaitPIDLockRelease", func() {
		for {
			err := syscall.Flock(int(f.Fd()), syscall.LOCK_EX)
			if !errors.Is(err, syscall.EINTR) {
				released <- err
				return
			}
		}
	})
	deadline := stepclock.NewTimer(PIDLockReleaseTimer, PIDLockReleaseTripwire)
	defer deadline.Stop()
	select {
	case err := <-released:
		d.logf("PID lock came free %s after its daemon was gone", time.Since(began))
		return err
	case <-deadline.C():
		return errors.New("the lock never came free")
	}
}

func (d *Daemon) releasePIDLock() {
	if d.pidFile != nil {
		syscall.Flock(int(d.pidFile.Fd()), syscall.LOCK_UN)
		d.pidFile.Close()
		d.pidFile = nil
	}
}

func (d *Daemon) handleConnection(conn net.Conn) {
	d.handleConnectionContext(d.life.Context(), conn)
}

func (d *Daemon) handleConnectionContext(ctx context.Context, conn net.Conn) {
	defer conn.Close()
	stopReading := context.AfterFunc(ctx, func() {
		_ = conn.SetReadDeadline(time.Now())
		_ = conn.SetWriteDeadline(time.Now().Add(defaultWSWriteTimeout))
	})
	defer stopReading()

	reader := bufio.NewReader(conn)
	data, err := readInitialSocketFrame(reader, protocol.MaxSocketFrameBytes)
	if err != nil {
		if errors.Is(err, os.ErrDeadlineExceeded) && d.stopping() {
			err = errDaemonStopping
		}
		if !errors.Is(err, io.EOF) {
			d.sendError(conn, err.Error())
		}
		return
	}

	helloID, helloParams, pluginMode, err := parsePluginHello(data)
	if pluginMode {
		if err != nil {
			_ = json.NewEncoder(conn).Encode(jsonRPCFailure(helloID, jsonRPCInvalidRequest, err.Error()))
			return
		}
		stopReading()
		d.handlePluginConnection(conn, reader, helloID, helloParams)
		return
	}

	release, held := d.life.Hold("handleConnection")
	if !held {
		d.sendError(conn, errDaemonStopping.Error())
		return
	}
	defer release()
	cmd, msg, err := protocol.ParseMessage(data)
	identity := parseSocketFrameIdentity(data)
	caller, callerProfile := d.callerIdentity(ctx, identity.terminal)
	if origin, remote := OriginOf(ctx); remote && (!origin.session.Active() || ctx.Err() != nil) {
		d.sendError(conn, "bridge session ended")
		return
	}
	if err == nil {
		place, declared := protocol.SocketPlacement(cmd, data)
		if !declared {
			d.sendError(conn, fmt.Sprintf("%s declares no placement", cmd))
			return
		}
		if place.Locator == protocol.LocatorHome {
			status := d.enrollmentStatus()
			if !status.IsHome() {
				asked, asksStatus := msg.(*protocol.UpdateStatusMessage)
				if asksStatus && (d.answerOwnUpdateRun(ctx, conn, asked) || d.answerUpdateStatusFromNotice(conn) || d.answerUpdateStatusAwayFromHome(ctx, conn)) {
					return
				}
				var answer bytes.Buffer
				out := io.Writer(conn)
				if asksStatus {
					out = io.MultiWriter(conn, &answer)
				}
				if err := d.router().Forward(ctx, data, forwardRequest{Caller: caller, CallerProfile: callerProfile}, bufferedSocket{Conn: conn, reader: reader}, out); err != nil {
					pausepoint.At(pausepoint.HomeForwardFailed)
					d.sendForwardFailure(conn, cmd, err)
					return
				}
				if asksStatus {
					d.recordHeardFleet(answer.Bytes())
				}
				return
			}
		}
	}
	by := socketCaller{daemon: d, session: cmp.Or(identity.source, caller)}
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}

	if origin, remote := OriginOf(ctx); remote {
		switch cmd {
		case protocol.CmdOpenSentFiles:
			if msg.(*protocol.OpenSentFilesMessage).TerminalID == nil {
				d.sendError(conn, fmt.Sprintf("open_sent_files is not supported from %s", origin.Name))
				return
			}
		}
	} else if cmd == protocol.CmdCodexMachine {
		d.sendRefusal(conn, "codex_machine is an internal bridge command", profiles.Errorf(profiles.CodeCrossProfile, "codex_machine is an internal bridge command"))
		return
	}
	if err := d.authorizeSocketCommand(callerProfile, cmd, msg); err != nil {
		d.sendRefusal(conn, err.Error(), err)
		return
	}
	if err := d.scopeGardenRequest(cmd, msg, callerProfile); err != nil {
		d.sendRefusal(conn, err.Error(), err)
		return
	}

	switch cmd {
	case protocol.CmdRecordAnalytics:
		d.handleRecordAnalytics(msg.(*protocol.RecordAnalyticsMessage), caller)
	case protocol.CmdDelegate:
		d.handleDelegate(ctx, conn, msg.(*protocol.DelegateMessage), by.Actor(), callerProfile)
	case protocol.CmdDelegateStatus:
		d.handleDelegateStatus(conn, msg.(*protocol.DelegateStatusMessage), callerProfile)

	case protocol.CmdDocDefine:
		d.handleDocDefine(conn, msg.(*protocol.DocDefineMessage))
	case protocol.CmdDocUndefine:
		d.handleDocUndefine(conn, msg.(*protocol.DocUndefineMessage))
	case protocol.CmdDocCollections:
		d.handleDocCollections(conn, msg.(*protocol.DocCollectionsMessage), callerProfile)
	case protocol.CmdDocPut:
		d.handleDocPut(conn, msg.(*protocol.DocPutMessage))
	case protocol.CmdDocGet:
		d.handleDocGet(conn, msg.(*protocol.DocGetMessage))
	case protocol.CmdDocDelete:
		d.handleDocDelete(conn, msg.(*protocol.DocDeleteMessage))
	case protocol.CmdDocQuery:
		d.handleDocQuery(conn, msg.(*protocol.DocQueryMessage))
	case protocol.CmdDocCount:
		d.handleDocCount(conn, msg.(*protocol.DocCountMessage))
	case protocol.CmdDocSubscribe:
		d.handleDocSubscribe(conn, msg.(*protocol.DocSubscribeMessage))

	case protocol.CmdAskOpen:
		d.handleAskOpen(conn, msg.(*protocol.AskOpenMessage))
	case protocol.CmdAskAmend:
		d.handleAskAmend(conn, msg.(*protocol.AskAmendMessage))

	case protocol.CmdUnregister:
		d.handleUnregister(conn, msg.(*protocol.UnregisterMessage), by.Actor())
	case protocol.CmdState:
		d.handleState(conn, msg.(*protocol.StateMessage))
	case protocol.CmdHookNotification:
		d.handleHookNotification(conn, msg.(*protocol.HookNotificationMessage))
	case protocol.CmdHookStopFailure:
		d.handleHookStopFailure(conn, msg.(*protocol.HookStopFailureMessage))
	case protocol.CmdHookCompaction:
		d.handleHookCompaction(conn, msg.(*protocol.HookCompactionMessage))
	case protocol.CmdSetSessionResumeID:
		d.handleObserveAgentConversation(ctx, conn, msg.(*protocol.SetSessionResumeIDMessage))
	case protocol.CmdSessionList:
		d.handleSessionList(conn, msg.(*protocol.SessionListMessage), callerProfile)
	case protocol.CmdSessionShow:
		d.handleSessionShow(conn, msg.(*protocol.SessionShowMessage), callerProfile)
	case protocol.CmdUpdateStatus:
		d.handleUpdateStatus(ctx, conn)
	case protocol.CmdUpdateRequest:
		d.handleUpdateRequest(conn, msg.(*protocol.UpdateRequestMessage), callerProfile)
	case protocol.CmdStartUpdate:
		d.handleStartStagedUpdate(conn, msg.(*protocol.StartUpdateMessage))
	case protocol.CmdStageFleet:
		d.handleStageFleet(ctx, conn, msg.(*protocol.StageFleetMessage))
	case protocol.CmdDeclineUpdate:
		d.sendError(conn, "only the attn app can decline an update")
	case protocol.CmdSessionReopen:
		d.handleSessionReopen(conn, msg.(*protocol.SessionReopenMessage))
	case protocol.CmdJoinHome:
		d.handleJoinHome(ctx, conn, msg.(*protocol.JoinHomeMessage))
	case protocol.CmdHomeDialStatus:
		d.handleHomeDialStatus(conn)
	case protocol.CmdHomeMove:
		d.handleHomeMove(ctx, conn, msg.(*protocol.HomeMoveMessage), caller)
	case protocol.CmdHomeMoveStatus:
		d.handleHomeMoveStatus(conn)
	case protocol.CmdHomeMoveRollback:
		d.handleHomeMoveRollback(ctx, conn)
	case protocol.CmdDropOutpostCopy:
		if err := d.dropStaleCopy(); err != nil {
			d.sendError(conn, err.Error())
		} else {
			d.sendOK(conn)
		}
	case protocol.CmdSetSessionPriority:
		priority := msg.(*protocol.SetSessionPriorityMessage)
		if err := d.setSessionPriority(priority); err != nil {
			d.sendError(conn, err.Error())
		} else {
			d.sendOK(conn)
		}
	case protocol.CmdSnoozeTurn:
		d.handleSnoozeTurnConn(conn, msg.(*protocol.SnoozeTurnMessage))
	case protocol.CmdWakeTurn:
		d.handleWakeTurnConn(conn, msg.(*protocol.WakeTurnMessage))
	case protocol.CmdRenameSession:
		d.handleRenameSessionConn(conn, msg.(*protocol.RenameSessionMessage))

	case protocol.CmdQuickCaptureSend:
		d.handleQuickCapture(conn, msg, callerProfile)
	case protocol.CmdAttachmentPut, protocol.CmdAttachmentGet, protocol.CmdAttachmentDiscard:
		d.handleAttachment(conn, msg, callerProfile)
	case protocol.CmdSenderPair:
		d.handleSenderPair(conn, msg.(*protocol.SenderPairMessage), caller, callerProfile)
	case protocol.CmdSenderList:
		d.handleSenderList(conn, msg.(*protocol.SenderListMessage), caller, callerProfile)
	case protocol.CmdSenderUnpair:
		d.handleSenderUnpair(conn, msg.(*protocol.SenderUnpairMessage), caller, callerProfile)
	case protocol.CmdSenderSessions:
		d.handleSenderSessions(conn, msg.(*protocol.SenderSessionsMessage))
	case protocol.CmdModelCallLog:
		d.handleModelCallLog(conn, msg.(*protocol.ModelCallLogMessage), caller, callerProfile)
	case protocol.CmdModelCosts:
		d.handleModelCosts(conn, msg.(*protocol.ModelCostsMessage), caller, callerProfile)
	case protocol.CmdSenderModelCall:
		d.handleSenderModelCall(conn, msg.(*protocol.SenderModelCallMessage))
	case protocol.CmdQuickCaptureGet, protocol.CmdQuickCaptureList:
		d.sendError(conn, "quick capture history is app-only; use the authenticated app WebSocket channel")
	case protocol.CmdSeedFileTransfer:
		d.handleSeedFileTransfer(ctx, conn, msg.(*protocol.SeedFileTransferMessage), by.Actor())
	case protocol.CmdSeedAuthorization:
		d.handleSeedAuthorization(conn, msg.(*protocol.SeedAuthorizationMessage), by.Actor())
	case protocol.CmdSeedTransition:
		d.handleSeedTransition(conn, msg.(*protocol.SeedTransitionMessage), by.Actor())
	case protocol.CmdSeedNote:
		d.handleSeedNote(conn, msg.(*protocol.SeedNoteMessage), by.Actor())
	case protocol.CmdSeedCheck:
		d.handleSeedCheck(ctx, conn, msg.(*protocol.SeedCheckMessage), by.Actor())
	case protocol.CmdSeedSendToChief:
		d.handleSeedSendToChief(conn, msg.(*protocol.SeedSendToChiefMessage), by.Actor())
	case protocol.CmdCrewCharterGet:
		d.handleCrewCharterGet(conn, msg.(*protocol.CrewCharterGetMessage), callerProfile)
	case protocol.CmdCrewCharterSet:
		d.handleCrewCharterSet(conn, msg.(*protocol.CrewCharterSetMessage), callerProfile)
	case protocol.CmdCrewHandoffsGet:
		d.handleCrewHandoffsGet(conn, msg.(*protocol.CrewHandoffsGetMessage), callerProfile)
	case protocol.CmdCrewHandoffGet:
		d.handleCrewHandoffGet(conn, msg.(*protocol.CrewHandoffGetMessage), callerProfile)
	case protocol.CmdStop:
		d.handleStop(conn, msg.(*protocol.StopMessage))
	case protocol.CmdFilesEdited:
		d.handleFilesEdited(conn, msg.(*protocol.FilesEditedMessage))
	case protocol.CmdBackgroundTaskStarted:
		d.handleBackgroundTaskStarted(conn, msg.(*protocol.BackgroundTaskStartedMessage))
	case protocol.CmdPullRequestCreated:
		d.handlePullRequestCreated(conn, msg.(*protocol.PullRequestCreatedMessage), caller)
	case protocol.CmdQuery:
		d.handleQuery(conn, msg.(*protocol.QueryMessage), callerProfile)
	case protocol.CmdRunCommand:
		d.serveRunCommand(ctx, conn, msg.(*protocol.RunCommandMessage), command.Caller{Session: caller, Profile: callerProfile})
	case protocol.CmdCallerSession:
		d.handleCallerSession(conn, caller)
	case protocol.CmdQueryPRs:
		d.handleQueryPRs(conn, msg.(*protocol.QueryPRsMessage))
	case protocol.CmdMutePR:
		d.handleMutePR(conn, msg.(*protocol.MutePRMessage))
	case protocol.CmdMuteRepo:
		d.handleMuteRepo(conn, msg.(*protocol.MuteRepoMessage))
	case protocol.CmdSetSessionContextWindowCap:
		m := msg.(*protocol.SetSessionContextWindowCapMessage)
		if err := d.setSessionContextWindowCap(m.SessionID, m.Cap); err != nil {
			d.sendError(conn, err.Error())
			return
		}
		d.sendOK(conn)
	case protocol.CmdCollapseRepo:
		d.handleCollapseRepo(conn, msg.(*protocol.CollapseRepoMessage))
	case protocol.CmdQueryRepos:
		d.handleQueryRepos(conn, msg.(*protocol.QueryReposMessage))
	case protocol.CmdQueryAuthors:
		d.handleQueryAuthors(conn, msg.(*protocol.QueryAuthorsMessage))
	case protocol.CmdFetchPRDetails:
		d.handleFetchPRDetails(conn, msg.(*protocol.FetchPRDetailsMessage))
	case protocol.CmdInjectTestPR:
		d.handleInjectTestPR(conn, msg.(*protocol.InjectTestPRMessage))
	case protocol.CmdInjectTestSession:
		d.handleInjectTestSession(conn, msg.(*protocol.InjectTestSessionMessage))
	case protocol.CmdOpenMarkdown:
		d.handleOpenMarkdown(ctx, conn, msg.(*protocol.OpenMarkdownMessage), caller, callerProfile)
	case protocol.CmdOpenSeed:
		d.handleOpenSeed(conn, msg.(*protocol.OpenSeedMessage), callerProfile)
	case protocol.CmdOpenSentFiles:
		d.handleOpenSentFiles(conn, msg.(*protocol.OpenSentFilesMessage), caller, callerProfile)
	case protocol.CmdCreateWorktree:
		d.handleCreateWorktree(conn, msg.(*protocol.CreateWorktreeMessage), callerProfile)
	case protocol.CmdDeleteWorktree:
		d.handleDeleteWorktree(conn, msg.(*protocol.DeleteWorktreeMessage), caller, callerProfile)
	case protocol.CmdKeptConversationList:
		d.handleKeptConversationList(conn, msg.(*protocol.KeptConversationListMessage), callerProfile)
	case protocol.CmdKeptConversationKeep:
		d.handleKeptConversationKeep(conn, msg.(*protocol.KeptConversationKeepMessage))
	case protocol.CmdKeptConversationForget:
		d.handleKeptConversationForget(conn, msg.(*protocol.KeptConversationForgetMessage))
	case protocol.CmdWorktreeList:
		d.handleWorktreeList(conn, msg.(*protocol.WorktreeListMessage), caller, callerProfile)
	case protocol.CmdWorktreeKeep:
		d.handleWorktreeKeep(ctx, conn, msg.(*protocol.WorktreeKeepMessage))
	case protocol.CmdWorktreeSweepLog:
		d.handleWorktreeSweepLog(conn, msg.(*protocol.WorktreeSweepLogMessage), caller, callerProfile)
	case protocol.CmdWorktreeRemovalPreview:
		d.handleWorktreeRemovalPreview(ctx, conn, msg.(*protocol.WorktreeRemovalPreviewMessage), caller, callerProfile)
	case protocol.CmdSurfaceStream:
		d.handleSurfaceStream(ctx, conn, reader, msg.(*protocol.SurfaceStreamMessage), caller, callerProfile)
	case protocol.CmdWorktreeRestore:
		d.handleWorktreeRestore(ctx, conn, msg.(*protocol.WorktreeRestoreMessage), caller, callerProfile)
	case protocol.CmdWorktreeDiscard:
		d.handleWorktreeDiscard(ctx, conn, msg.(*protocol.WorktreeDiscardMessage), caller, callerProfile)
	case protocol.CmdWorktreeRefresh:
		d.handleWorktreeRefresh(conn, msg.(*protocol.WorktreeRefreshMessage))
	default:
		if h, ok := d.socketCommands[cmd]; ok {
			if callerProfile != "" {
				switch m := msg.(type) {
				case *protocol.CodexStatusMessage:
					if strings.TrimSpace(protocol.Deref(m.Profile)) == "" {
						copied := *m
						copied.Profile = protocol.Ptr(callerProfile)
						msg = &copied
					}
				case *protocol.CodexMachinesMessage:
					if strings.TrimSpace(protocol.Deref(m.Profile)) == "" {
						copied := *m
						copied.Profile = protocol.Ptr(callerProfile)
						msg = &copied
					}
				case *protocol.RestartSharedCodexMessage:
					if strings.TrimSpace(m.ProfileID) == "" {
						copied := *m
						copied.ProfileID = callerProfile
						msg = &copied
					}
				}
			}
			_ = json.NewEncoder(conn).Encode(h(ctx, msg))
			return
		}
		d.sendError(conn, "unknown command")
	}
}

func (d *Daemon) projectSessionEvent(event string, sessionID protocol.SessionID) {
	decorated := d.sessionForBroadcast(d.store.Get(sessionID))
	if decorated == nil {
		return
	}
	d.projectSessionMessage(decorated.ProfileID, decorated.ID, &protocol.WebSocketEvent{
		Event:   event,
		Session: decorated,
	})
}

func (d *Daemon) projectSessionUnregistered(ev bus.Event) {
	session, ok := decodeFact[*protocol.Session](d, ev)
	if !ok || session == nil {
		return
	}
	d.projectSessionMessage(session.ProfileID, session.ID, &protocol.WebSocketEvent{
		Event:   protocol.EventSessionUnregistered,
		Session: session,
	})
}

func (d *Daemon) handleUnregister(conn net.Conn, msg *protocol.UnregisterMessage, by who.Actor) {
	lease, droppedLaunch := d.acquireSessionCloseLock(msg.ID)
	if droppedLaunch {
		d.sendOK(conn)
		return
	}
	teardown, err := d.prepareSessionTeardownLocked(msg.ID, lease)
	if err != nil {
		d.sendError(conn, fmt.Sprintf("prepare session teardown: %v", err))
		return
	}
	if err := d.commitSessionUnregister(msg.ID, store.SessionClose{By: by}); err != nil {
		d.cancelSessionTeardown(msg.ID, teardown)
		d.sendError(conn, fmt.Sprintf("close session: %v", err))
		return
	}
	d.sendOK(conn)

	if teardown != nil {
		d.terminateSessionAsync(msg.ID, syscall.SIGTERM, teardown)
	}
}

var hookTurns = map[string]harness.Turn{
	protocol.StateWorking:         harness.TurnRunning,
	protocol.StatePendingApproval: harness.TurnApproval,
	protocol.StateWaitingInput:    harness.TurnQuestion,
	protocol.StateIdle:            harness.TurnEnded,
}

func (d *Daemon) handleState(conn net.Conn, msg *protocol.StateMessage) {
	sessionID := d.sessionInTerminal(msg.ID)
	d.logf("hook evidence: id=%s state=%s", sessionID, msg.State)
	d.tracePermissionMode(sessionID, protocol.Deref(msg.PermissionMode))
	d.traceStateEvidence(sessionID, sessionmonitor.Origin{Source: sessionmonitor.StateSourceHook}, msg.State)
	d.events().Turn(harness.FromTerminal(msg.ID), time.Now(), harness.TurnEvent{Turn: hookTurns[msg.State]})
	if strings.EqualFold(strings.TrimSpace(protocol.Deref(msg.HookEvent)), "user_prompt_submit") &&
		strings.TrimSpace(protocol.Deref(msg.Prompt)) != "" {
		d.events().Prompt(harness.FromTerminal(msg.ID), time.Now(), harness.Prompt{Text: protocol.Deref(msg.Prompt), Live: true, Titles: true})
	} else {
		d.touchSession(sessionID)
	}
	d.sendOK(conn)
}

func (d *Daemon) persistResumeSessionID(sessionID protocol.SessionID, resumeSessionID string) (*sessionmonitor.ConversationReceipt, error) {
	if monitor := d.sessionMonitor(sessionID); monitor != nil {
		receipt, accepted := monitor.ObserveResumeID(resumeSessionID)
		if !accepted {
			return nil, errors.New("resume conversation could not be saved")
		}
		return receipt, nil
	}
	if _, err := d.store.TransitionSessionResumeID(sessionID, resumeSessionID); err != nil {
		return nil, err
	}
	return nil, nil
}

func (d *Daemon) handleStop(conn net.Conn, msg *protocol.StopMessage) {
	d.stopHookReported(msg)
	d.sendOK(conn)
}

func (d *Daemon) stopHookReported(msg *protocol.StopMessage) {
	sessionID := d.sessionInTerminal(msg.ID)
	monitor := d.monitorInTerminal(msg.ID, sessionID)
	reportedTranscriptPath := strings.TrimSpace(msg.TranscriptPath)
	var stopSession *protocol.Session
	if pid, err := d.store.SessionProfileID(sessionID); err == nil {
		stopSession = d.profileStore(pid).GetSession(sessionID)
	}
	msg.TranscriptPath = d.resolveStopTranscriptPath(stopSession, reportedTranscriptPath)
	if monitor != d.sessionMonitor(sessionID) {
		msg.TranscriptPath = monitor.SessionFacts().Path
	}
	if reportedTranscriptPath != "" && msg.TranscriptPath != reportedTranscriptPath {
		d.logf("handleStop: ignored transcript path for session=%s: reported=%s bound=%s", sessionID, reportedTranscriptPath, msg.TranscriptPath)
	}
	d.logf("handleStop: session=%s, transcript_path=%s", sessionID, msg.TranscriptPath)

	relaxBackgroundWork := monitor.Policy().ChiefOfStaff
	classifies := !monitor.ConsumeForcedStop()
	if classifies {
		monitor.CancelAutoSettle("stop judged")
	}
	stop := &harness.Stop{
		Left:       &harness.Left{BackgroundWork: !relaxBackgroundWork && hasRunningWork(msg), PendingCron: hasScheduledWork(msg)},
		Yielded:    stopIsNonTerminal(msg, relaxBackgroundWork),
		Classifies: classifies,
	}
	monitor.RecordBackgroundTasks(msg.BackgroundTasks, time.Now())
	d.events().Turn(harness.FromTerminal(msg.ID), time.Now(), harness.TurnEvent{Turn: harness.TurnEnded, Stop: stop})
	if stop.Yielded {
		tasks := strings.Join(runningWork(msg), ", ")
		d.logf(
			"handleStop: non-terminal stop session=%s scheduled_work=%d running_work=[%s]",
			sessionID, protocol.Deref(msg.ScheduledWork), tasks,
		)
		d.traceStateEvidence(
			sessionID,
			sessionmonitor.Origin{Source: sessionmonitor.StateSourceStopHook, Detail: "non-terminal stop: " + tasks},
			"",
		)
		if !classifies {
			d.logf("handleStop: skipping yield classification for daemon-terminated session=%s", sessionID)
			return
		}
		classification := sessionmonitor.StopClassification{
			Yielded:                true,
			RunningBackgroundTasks: runningWork(msg),
		}
		d.life.Go("classifyStop", func() { monitor.ClassifyStop(msg.TranscriptPath, classification) })
		return
	}

	if monitor.Session() != "" {
		monitor.EnsureTranscriptWatcher(msg.TranscriptPath)
	}

	if monitor != nil {
		target, _ := monitor.TitleTarget()
		native := d.adapterOf(target.Agent, d.kindOf(monitor.Session())).Conversations().IDFromPath(msg.TranscriptPath)
		if native != "" {
			monitor.ProposeConversation(sessionmonitor.ConversationObservation{NativeID: native, TranscriptPath: msg.TranscriptPath}, sessionmonitor.ConversationObserved, "", "")
		}
	}
	monitor.Touch(time.Now())

	if !classifies {
		d.logf("handleStop: skipping classification for daemon-terminated session=%s", sessionID)
		return
	}

	d.life.Go("classifySessionState", func() { monitor.ClassifyStop(msg.TranscriptPath, sessionmonitor.StopClassification{}) })
	d.life.Go("maybeGenerateSessionTitle", func() { monitor.TitleFromTranscript(msg.TranscriptPath) })
}

func (d *Daemon) resolveStopTranscriptPath(session *protocol.Session, reported string) string {
	if exact := d.resolveTranscriptPathForSession(session, ""); exact != "" {
		return exact
	}
	if session != nil && strings.TrimSpace(d.store.GetSessionTranscriptPath(session.ID)) != "" {
		return ""
	}
	return strings.TrimSpace(reported)
}

func (d *Daemon) resolveTranscriptPathForSession(session *protocol.Session, transcriptPath string) string {
	path := strings.TrimSpace(transcriptPath)
	if session == nil {
		return path
	}

	if path != "" {
		if _, err := os.Stat(path); err == nil {
			return path
		}
	}

	if bound := strings.TrimSpace(d.store.GetSessionTranscriptPath(session.ID)); bound != "" {
		if _, err := os.Stat(bound); err == nil {
			return bound
		}
	}

	if watched := d.sessionMonitor(session.ID).LiveTranscriptPath(session.Agent); watched != "" {
		return watched
	}

	return path
}

func cloneSession(session *protocol.Session) *protocol.Session {
	if session == nil {
		return nil
	}
	clone := *session
	return &clone
}

func (d *Daemon) sessionForBroadcast(session *protocol.Session) *protocol.Session {
	return d.sessionForBroadcastWithView(session, nil)
}

func (d *Daemon) sessionForBroadcastWithView(session *protocol.Session, viewOverride *sessionmonitor.View) *protocol.Session {
	dispatchers := d.gardenDispatchersBySession()
	var parties parties
	if session != nil {
		if _, dispatched := dispatchers[session.ID]; dispatched {
			parties = d.partiesNow()
		}
	}
	decorated := d.sessionForBroadcastWithChiefOfStaff(
		session,
		viewOverride,
		d.profileChiefs(),
		d.delegatedFromChiefSessionIDs(),
		d.crewMembersBySession(),
		d.botsBySession(),
		d.gardenDispatchSeedsBySession(),
		dispatchers,
		d.sessionRoutings(),
		parties,
	)
	if decorated != nil {
		decorated.DelegationRole = d.sessionDelegationRoles()[decorated.ID]
		var inAutomationsQueue bool
		decorated.Automation, inAutomationsQueue = d.automationProvenanceForSession(decorated.ID)
		if root := dispatchRoot(decorated.ID, dispatchers); root != decorated.ID {
			_, inAutomationsQueue = d.automationProvenanceForSession(root)
		}
		decorated.AutomationsQueue = automationsQueueField(inAutomationsQueue)
		decorated.PullRequests = d.sessionPullRequestsForSession(decorated)
		decorated.ConversationSharedWith = d.conversationsSharedByLiveSessions()[decorated.ID]
		if launch, ok := d.store.SessionLaunch(decorated.ID); ok {
			decorated.Launch = wireLaunch(launch)
		}
		if d.store != nil {
			if bells, err := d.store.LiveSessionPhonePushBells(decorated.ProfileID, string(decorated.ID), d.clock.Now()); err == nil {
				if bell, ok := store.EffectivePhonePushBell(bells, ""); ok {
					decorated.PushBell = wireSessionPushBell(bell)
				}
			}
		}
	}
	return decorated
}

func (d *Daemon) sessionForBroadcastWithChiefOfStaff(
	session *protocol.Session,
	viewOverride *sessionmonitor.View,
	chiefs map[string]protocol.SessionID,
	delegatedFromChief map[protocol.SessionID]bool,
	crewBySession map[protocol.SessionID]crew.Member,
	botBySession map[protocol.SessionID]string,
	seedBySession map[protocol.SessionID]string,
	dispatcherBySession map[protocol.SessionID]who.Actor,
	routings map[protocol.SessionID]string,
	parties parties,
) *protocol.Session {
	clone := cloneSession(session)
	if clone == nil {
		return nil
	}
	if d.store != nil {
		clone.TerminalExit = d.sessionExit(clone.ID)
	}
	if viewOverride != nil {
		applyCommittedViewToSession(clone, *viewOverride)
	} else {
		d.decorateSessionWithMonitorState(clone)
	}
	d.decorateSessionWithSnooze(clone)
	d.decorateChiefOfStaff(clone, chiefs)
	d.decorateDelegatedFromChief(clone, delegatedFromChief)
	d.decorateCrewMember(clone, crewBySession)
	d.decorateBot(clone, botBySession)
	d.decorateSessionSeed(clone, seedBySession)
	d.decorateSessionDispatcher(clone, dispatcherBySession, parties)
	d.decorateSessionRouting(clone, routings, dispatcherBySession)
	if seedBySession[clone.ID] != "" && clone.SeedID == nil {
		clone.Dispatcher, clone.DispatcherSessionID, clone.ClosedDispatchers = nil, nil, nil
		clone.DelegatedFromChief = nil
	}
	d.decorateSessionWithCost(clone)
	d.decorateSessionWithTitle(clone)
	d.decorateSessionWithTerminalBuild(clone)
	d.decorateSessionWithTurn(clone)
	d.decorateSessionAttention(clone)
	d.decorateSessionHidden(clone)
	d.decorateSessionForkOffer(clone)
	return clone
}

func (d *Daemon) sessionsForBroadcast(sessions []*protocol.Session) []protocol.Session {
	if len(sessions) == 0 {
		return nil
	}
	chiefs := d.profileChiefs()
	delegatedFromChief := d.delegatedFromChiefSessionIDs()
	crewBySession := d.crewMembersBySession()
	botBySession := d.botsBySession()
	seedBySession := d.gardenDispatchSeedsBySession()
	dispatcherBySession := d.gardenDispatchersBySession()
	var parties parties
	if len(dispatcherBySession) > 0 {
		parties = d.partiesNow()
	}
	routings := d.sessionRoutings()
	rolesBySession := d.sessionDelegationRoles()
	bySession, inAutomationsQueue := d.latestAutomationProvenance()
	pullRequestWatchesByPR := d.pullRequestWatchesByPR()
	ids := make([]protocol.SessionID, 0, len(sessions))
	for _, session := range sessions {
		ids = append(ids, session.ID)
	}
	pullRequestsBySession := d.store.SessionPullRequestsOf(withWatchHolders(ids, pullRequestWatchesByPR))
	sharedConversations := d.conversationsSharedByLiveSessions()
	launches := d.store.SessionLaunches()
	pushBells, _ := d.store.LiveAllPhonesSessionBells(d.clock.Now())
	out := make([]protocol.Session, 0, len(sessions))
	for _, session := range sessions {
		if decorated := d.sessionForBroadcastWithChiefOfStaff(session, nil, chiefs, delegatedFromChief, crewBySession, botBySession, seedBySession, dispatcherBySession, routings, parties); decorated != nil {
			decorated.DelegationRole = rolesBySession[decorated.ID]
			decorated.Automation = bySession[decorated.ID]
			decorated.AutomationsQueue = automationsQueueField(inAutomationsQueue[dispatchRoot(decorated.ID, dispatcherBySession)])
			decorated.ConversationSharedWith = sharedConversations[decorated.ID]
			if launch, ok := launches[decorated.ID]; ok {
				decorated.Launch = wireLaunch(launch)
			}
			if bell, ok := pushBells[decorated.ID]; ok {
				decorated.PushBell = wireSessionPushBell(bell)
			}
			addresses := []who.Address{who.ToSession(decorated.ID)}
			if member, bound := crewBySession[decorated.ID]; bound {
				addresses = append(addresses, who.Member(member.Key).Address())
			}
			decorated.PullRequests = d.sessionPullRequestsForBroadcast(d.sessionPullRequestRecords(decorated.ID, addresses, pullRequestsBySession, pullRequestWatchesByPR), addresses, pullRequestWatchesByPR)
			out = append(out, *decorated)
		}
	}
	return out
}

func (d *Daemon) sessionDelegationRoles() map[protocol.SessionID]*protocol.SessionDelegationRole {
	roles, err := d.store.SessionDelegationRoles()
	if err != nil {
		d.logf("session delegation roles: %v", err)
	}
	return roles
}

func (d *Daemon) broadcastSessionStateChanged(sessionID protocol.SessionID) {
	d.publishFact(FactSessionStateChanged, string(sessionID), d.sessionRuntimeFactPayload(sessionID))
}

func (d *Daemon) projectSessionStateChangedEvent(ev bus.Event) {
	sessionID := protocol.SessionID(ev.Subject)
	if payload, ok := decodeSessionRuntimeFact(ev); ok {
		session := d.store.Get(sessionID)
		if session == nil {
			return
		}
		view := payload.Snapshot.toView()
		decorated := d.sessionForBroadcastWithView(session, &view)
		if decorated == nil {
			return
		}
		d.projectSessionMessage(decorated.ProfileID, decorated.ID, &protocol.WebSocketEvent{
			Event:   protocol.EventSessionStateChanged,
			Session: decorated,
		})
		return
	}
	d.projectSessionStateChanged(sessionID)
}

func (d *Daemon) projectSessionStateChanged(sessionID protocol.SessionID) {
	session := d.store.Get(sessionID)
	decorated := d.sessionForBroadcast(session)
	if decorated == nil {
		return
	}
	d.projectSessionMessage(decorated.ProfileID, decorated.ID, &protocol.WebSocketEvent{
		Event:   protocol.EventSessionStateChanged,
		Session: decorated,
	})
}

type rateLimitWindow struct {
	ResetAt string `json:"reset_at"`
}

func (d *Daemon) broadcastRateLimited(resource string, resetAt time.Time) {
	d.publishFact(FactRateLimited, resource, rateLimitWindow{
		ResetAt: string(protocol.NewTimestamp(resetAt)),
	})
}

func (d *Daemon) projectRateLimited(ev bus.Event) {
	window, ok := decodeFact[rateLimitWindow](d, ev)
	if !ok {
		return
	}
	d.wsHub.PublishGlobal(&protocol.WebSocketEvent{
		Event:             protocol.EventRateLimited,
		RateLimitResource: protocol.Ptr(ev.Subject),
		RateLimitResetAt:  protocol.Ptr(window.ResetAt),
	})
}

func (d *Daemon) handleFilesEdited(conn net.Conn, msg *protocol.FilesEditedMessage) {
	sessionID := d.sessionInTerminal(msg.ID)
	var paths []string
	for _, path := range msg.Paths {
		path = strings.TrimSpace(path)
		if !filepath.IsAbs(path) {
			continue
		}
		switch strings.ToLower(filepath.Ext(path)) {
		case ".md", ".markdown", ".attndoc":
			paths = append(paths, path)
		}
	}
	if len(paths) == 0 {
		d.sendOK(conn)
		return
	}
	if err := d.events().Tool(sessionID, harness.ToolUse{EditedFiles: paths}); err != nil {
		d.sendError(conn, err.Error())
		return
	}
	d.sendOK(conn)
}

func (d *Daemon) handleCallerSession(conn net.Conn, caller protocol.SessionID) {
	resp := protocol.Response{Ok: true}
	if caller != "" {
		resp.CallerSessionID = protocol.Ptr(caller)
	}
	json.NewEncoder(conn).Encode(resp)
}

func (d *Daemon) handleQuery(conn net.Conn, msg *protocol.QueryMessage, callerProfile string) {
	var sessions []*protocol.Session
	if callerProfile != "" {
		sessions = d.profileStore(callerProfile).ListSessions(protocol.Deref(msg.Filter))
	} else {
		sessions = d.store.List(protocol.Deref(msg.Filter))
	}
	profiles, err := d.liveProtocolProfiles()
	if err != nil {
		d.sendError(conn, "query: "+err.Error())
		return
	}
	if callerProfile != "" {
		filtered := make([]protocol.Profile, 0, 1)
		for _, p := range profiles {
			if p.ID == callerProfile {
				filtered = append(filtered, p)
			}
		}
		profiles = filtered
	}
	resp := protocol.Response{
		Ok:       true,
		Sessions: d.sessionsForBroadcast(sessions),
		Profiles: profiles,
	}
	json.NewEncoder(conn).Encode(resp)
}

func (d *Daemon) runList(ctx context.Context, c command.Caller, a command.ListArgs) (any, error) {
	profiles, err := d.liveProtocolProfiles()
	if err != nil {
		return nil, err
	}
	result := protocol.ListResult{Sessions: []protocol.Session{}, Profiles: []protocol.Profile{}}
	for _, profile := range profiles {
		if c.Sees(profile.ID) {
			result.Profiles = append(result.Profiles, profile)
		}
	}
	for _, session := range d.sessionsForBroadcast(d.sessionsForCaller(c)) {
		if c.Sees(session.ProfileID) {
			result.Sessions = append(result.Sessions, session)
		}
	}
	return result, nil
}

func (d *Daemon) handleQueryPRs(conn net.Conn, msg *protocol.QueryPRsMessage) {
	prs := d.store.ListPRs(protocol.Deref(msg.Filter))
	resp := protocol.Response{
		Ok:  true,
		Prs: protocol.PRsToValues(prs),
	}
	json.NewEncoder(conn).Encode(resp)
}

func (d *Daemon) handleMutePR(conn net.Conn, msg *protocol.MutePRMessage) {
	d.store.ToggleMutePR(msg.ID)
	d.sendOK(conn)
}

func (d *Daemon) handleMuteRepo(conn net.Conn, msg *protocol.MuteRepoMessage) {
	d.store.ToggleMuteRepo(msg.Repo)
	d.sendOK(conn)
}

func (d *Daemon) handleCollapseRepo(conn net.Conn, msg *protocol.CollapseRepoMessage) {
	d.store.SetRepoCollapsed(msg.Repo, msg.Collapsed)
	d.sendOK(conn)
}

func (d *Daemon) handleQueryRepos(conn net.Conn, msg *protocol.QueryReposMessage) {
	repos := d.store.ListRepoStates()
	resp := protocol.Response{
		Ok:    true,
		Repos: protocol.RepoStatesToValues(repos),
	}
	json.NewEncoder(conn).Encode(resp)
}

func (d *Daemon) handleQueryAuthors(conn net.Conn, msg *protocol.QueryAuthorsMessage) {
	authors := d.store.ListAuthorStates()
	resp := protocol.Response{
		Ok:      true,
		Authors: protocol.AuthorStatesToValues(authors),
	}
	json.NewEncoder(conn).Encode(resp)
}

func (d *Daemon) fetchPRDetailsForID(id string) ([]*protocol.PR, error) {
	if !d.githubAvailable() {
		return nil, fmt.Errorf("GitHub client not available")
	}

	host, repo, number, err := protocol.ParsePRID(id)
	if err != nil {
		return nil, err
	}

	client, ok := d.ghRegistry.Get(host)
	if !ok {
		return nil, fmt.Errorf("no client for host %s", host)
	}

	changed, err := d.fetchPRDetails(client, id, repo, number)
	if err != nil {
		return nil, fmt.Errorf("fetch details for %s: %w", id, err)
	}
	if changed {
		d.publishFact(FactPRDetailsChanged, id, nil)
	}

	return d.store.ListPRsByRepoHost(repo, host), nil
}

func (d *Daemon) handleFetchPRDetails(conn net.Conn, msg *protocol.FetchPRDetailsMessage) {
	updatedPRs, err := d.fetchPRDetailsForID(msg.ID)
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}

	resp := protocol.Response{
		Ok:  true,
		Prs: protocol.PRsToValues(updatedPRs),
	}
	json.NewEncoder(conn).Encode(resp)
}

func (d *Daemon) sendOK(conn net.Conn) {
	resp := protocol.Response{Ok: true}
	json.NewEncoder(conn).Encode(resp)
}

func (d *Daemon) sendError(conn net.Conn, errMsg string) {
	resp := protocol.Response{Ok: false, Error: protocol.Ptr(errMsg)}
	json.NewEncoder(conn).Encode(resp)
}

func (d *Daemon) sendForwardFailure(conn net.Conn, cmd string, err error) {
	if cmd == protocol.CmdRunCommand {
		json.NewEncoder(conn).Encode(command.Response(nil, homeForwardRefusal(err)))
		return
	}
	d.sendError(conn, err.Error())
}

func (d *Daemon) sendRefusal(conn net.Conn, message string, err error) {
	json.NewEncoder(conn).Encode(protocol.Response{Ok: false, Error: protocol.Ptr(message), Refusal: protocol.RefusalOf(err)})
}

type successfulPRObservation struct {
	prs        []*protocol.PR
	observedAt time.Time
}

func (d *Daemon) pollPRs() {
	d.log("PR polling loop started (90s interval)")

	d.doPRPoll()
	d.every(prPollTimer, 90*time.Second, d.doPRPoll)
}

const prPollTimer stepclock.Name = "daemon-pr-poll"

func (d *Daemon) doPRPoll() {
	homeCtx, ok := d.home.Context()
	if !d.githubAvailable() || !ok {
		return
	}
	d.prRefreshMu.Lock()

	observedByHost := make(map[string]successfulPRObservation)
	var earliestReset time.Time

	for _, host := range d.ghRegistry.Hosts() {
		if homeCtx.Err() != nil {
			break
		}
		client, ok := d.ghRegistry.Get(host)
		if !ok {
			continue
		}

		if limited, resetAt := client.IsRateLimited("search"); limited {
			d.logf("PR poll skipped for %s: search API rate limited until %s", host, resetAt.Format(time.RFC3339))
			if earliestReset.IsZero() || resetAt.Before(earliestReset) {
				earliestReset = resetAt
			}
			continue
		}

		observedAt := time.Now()
		prs, err := client.FetchAll()
		if err != nil {
			if errors.Is(err, github.ErrRateLimited) {
				if info := client.GetRateLimit("search"); info != nil {
					d.logf("PR poll rate limited for %s until %s", host, info.ResetAt.Format(time.RFC3339))
					if earliestReset.IsZero() || info.ResetAt.Before(earliestReset) {
						earliestReset = info.ResetAt
					}
				} else {
					d.logf("PR poll rate limited for %s (unknown reset time)", host)
					resetAt := time.Now().Add(60 * time.Second)
					if earliestReset.IsZero() || resetAt.Before(earliestReset) {
						earliestReset = resetAt
					}
				}
				continue
			}
			d.logf("PR poll error for %s: %v", host, err)
			continue
		}

		observedByHost[host] = successfulPRObservation{prs: prs, observedAt: observedAt}
	}

	if !earliestReset.IsZero() {
		d.broadcastRateLimited("search", earliestReset)
	}

	if homeCtx.Err() != nil {
		d.prRefreshMu.Unlock()
		return
	}
	stored := d.life.Do("doPRPoll", func() { d.storePRPoll(observedByHost) })
	d.prRefreshMu.Unlock()
	if stored && homeCtx.Err() == nil {
		d.doDetailRefresh(homeCtx)
	}
}

func (d *Daemon) saveObservedPRs(observedByHost map[string]successfulPRObservation) ([]*protocol.PR, error) {
	prsByHost := make(map[string][]*protocol.PR, len(observedByHost))
	for host, observation := range observedByHost {
		prsByHost[host] = observation.prs
	}
	pausepoint.At(pausepoint.PRPollSaving)
	changes, err := d.store.ReplacePRsOfHosts(prsByHost)
	if err != nil {
		return nil, err
	}
	d.publishPRChanges(changes)
	return d.store.ListPRs(""), nil
}

func (d *Daemon) storePRPoll(observedByHost map[string]successfulPRObservation) {
	if currentPRs, err := d.saveObservedPRs(observedByHost); err != nil {
		d.logf("PR poll: saving results: %v", err)
	} else {
		waiting := 0
		for _, pr := range currentPRs {
			if pr.State == protocol.PRStateWaiting && !pr.Muted {
				waiting++
			}
		}
		d.logf("PR poll: %d PRs (%d waiting)", len(currentPRs), waiting)
	}

	for host, observation := range observedByHost {
		d.observeGitHubReviewRequests(host, observation.prs, observation.observedAt)
	}
}

func (d *Daemon) doDetailRefresh(homeCtx context.Context) {
	if !d.githubAvailable() || homeCtx.Err() != nil {
		return
	}

	if !d.life.Do("doDetailRefresh", d.store.DecayHeatStates) {
		return
	}

	prs := d.store.GetPRsNeedingDetailRefresh()
	if len(prs) == 0 {
		return
	}

	d.logf("Detail refresh: %d PRs need refresh", len(prs))

	var changedIDs []string
	limitedHosts := make(map[string]time.Time)
	for _, pr := range prs {
		if homeCtx.Err() != nil {
			break
		}
		host := pr.Host
		if host == "" {
			if parsedHost, _, _, err := protocol.ParsePRID(pr.ID); err == nil {
				host = parsedHost
			}
		}
		if host == "" {
			continue
		}
		if _, limited := limitedHosts[host]; limited {
			continue
		}

		client, ok := d.ghRegistry.Get(host)
		if !ok {
			continue
		}

		if limited, resetAt := client.IsRateLimited("core"); limited {
			d.logf("Detail refresh: %s rate limited until %v", host, resetAt)
			limitedHosts[host] = resetAt
			continue
		}

		changed, err := d.fetchPRDetails(client, pr.ID, pr.Repo, pr.Number)
		if err != nil {
			if errors.Is(err, github.ErrRateLimited) {
				if info := client.GetRateLimit("core"); info != nil {
					d.logf("Detail refresh: %s rate limited, stopping host refresh", host)
					limitedHosts[host] = info.ResetAt
				}
				continue
			}
			d.logf("Failed to refresh details for %s: %v", pr.ID, err)
			continue
		}
		if changed {
			changedIDs = append(changedIDs, pr.ID)
		}
	}

	if len(limitedHosts) > 0 {
		var earliest time.Time
		for _, resetAt := range limitedHosts {
			if resetAt.IsZero() {
				continue
			}
			if earliest.IsZero() || resetAt.Before(earliest) {
				earliest = resetAt
			}
		}
		if !earliest.IsZero() {
			d.broadcastRateLimited("core", earliest)
		}
	}

	d.publishPRDetailsChanged("Detail refresh", changedIDs)
}

func (d *Daemon) publishPRDetailsChanged(origin string, ids []string) {
	if len(ids) == 0 {
		return
	}
	d.logf("%s: details changed on %d PRs", origin, len(ids))
	facts := make([]bus.Event, len(ids))
	for i, id := range ids {
		facts[i] = bus.Event{Name: FactPRDetailsChanged, Subject: id}
	}
	d.publishFacts(facts)
}

func (d *Daemon) fetchAllPRDetails(homeCtx context.Context) (askedEveryPR bool) {
	if !d.githubAvailable() || homeCtx.Err() != nil {
		return false
	}

	allPRs := d.store.ListPRs("")
	if len(allPRs) == 0 {
		return false
	}

	d.logf("App launch: fetching details for %d PRs", len(allPRs))

	var changedIDs []string
	limitedHosts := make(map[string]time.Time)
	for _, pr := range allPRs {
		if homeCtx.Err() != nil {
			break
		}
		if pr.Muted {
			continue
		}
		repoState := d.store.GetRepoState(pr.Repo)
		if repoState != nil && repoState.Muted {
			continue
		}

		host := pr.Host
		if host == "" {
			if parsedHost, _, _, err := protocol.ParsePRID(pr.ID); err == nil {
				host = parsedHost
			}
		}
		if host == "" {
			continue
		}
		if _, limited := limitedHosts[host]; limited {
			continue
		}

		client, ok := d.ghRegistry.Get(host)
		if !ok {
			d.logf("App launch: no client for host %s", host)
			continue
		}

		if limited, resetAt := client.IsRateLimited("core"); limited {
			d.logf("App launch: %s rate limited until %v", host, resetAt)
			limitedHosts[host] = resetAt
			continue
		}

		changed, err := d.fetchPRDetails(client, pr.ID, pr.Repo, pr.Number)
		if err != nil {
			if errors.Is(err, github.ErrRateLimited) {
				if info := client.GetRateLimit("core"); info != nil {
					d.logf("App launch: %s rate limited, stopping host fetch loop", host)
					limitedHosts[host] = info.ResetAt
				}
				continue
			}
			d.logf("Failed to fetch details for %s: %v", pr.ID, err)
			continue
		}
		if changed {
			changedIDs = append(changedIDs, pr.ID)
		}
	}

	if len(limitedHosts) > 0 {
		var earliest time.Time
		for _, resetAt := range limitedHosts {
			if resetAt.IsZero() {
				continue
			}
			if earliest.IsZero() || resetAt.Before(earliest) {
				earliest = resetAt
			}
		}
		if !earliest.IsZero() {
			d.broadcastRateLimited("core", earliest)
		}
	}

	d.publishPRDetailsChanged("App launch", changedIDs)
	return len(limitedHosts) == 0 && homeCtx.Err() == nil
}

func (d *Daemon) handleInjectTestPR(conn net.Conn, msg *protocol.InjectTestPRMessage) {
	if msg.PR.ID == "" {
		d.sendError(conn, "PR ID cannot be empty")
		return
	}

	existing := d.store.GetPR(msg.PR.ID)
	d.store.AddPR(&msg.PR)
	d.sendOK(conn)

	if existing == nil {
		d.publishFact(FactPRAppeared, msg.PR.ID, nil)
	} else {
		d.publishFact(FactPRUpdated, msg.PR.ID, nil)
	}
}

func (d *Daemon) handleInjectTestSession(conn net.Conn, msg *protocol.InjectTestSessionMessage) {
	if msg.Session.ID == "" {
		d.sendError(conn, "Session ID cannot be empty")
		return
	}

	msg.Session.Agent = harnessID(msg.Session.Agent)
	stampSessionTimestamps(&msg.Session, string(protocol.TimestampNow()))
	profile, err := d.requestedOrRecentProfile(msg.Session.ProfileID)
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	msg.Session.ProfileID = profile.ID
	if member := strings.TrimSpace(protocol.Deref(msg.Session.CrewMember)); member != "" {
		if _, err := d.claimCrewBinding(member, msg.Session.ID); err != nil {
			d.sendError(conn, fmt.Sprintf("crew bind %q: %v", member, err))
			return
		}
	}
	if err := d.store.AddChecked(&msg.Session, msg.Session.Label); err != nil {
		d.releaseCrewBindingIfSession(msg.Session.ID)
		d.sendError(conn, err.Error())
		return
	}
	if member := strings.TrimSpace(protocol.Deref(msg.Session.CrewMember)); member != "" {
		d.recordMemberSession(member, msg.Session.ID)
	}
	if !protocol.Deref(msg.Unplaced) {
		d.placeLaunchedSession(&msg.Session, &launchPlacement{direction: layouttree.DirectionVertical, focus: true})
	}
	d.startSessionMonitorSeeded(&msg.Session, sessionmonitor.Evidence{})
	d.publishFact(FactSessionRegistered, string(msg.Session.ID), nil)
	d.sendOK(conn)
}

func (d *Daemon) RefreshPRs() {
	if !d.githubAvailable() {
		return
	}
	d.doPRPoll()
}

func (d *Daemon) doRefreshPRsWithResult() error {
	if !d.githubAvailable() {
		return fmt.Errorf("GitHub client not available")
	}
	d.prRefreshMu.Lock()
	defer d.prRefreshMu.Unlock()

	observedByHost := make(map[string]successfulPRObservation)
	var firstErr error

	for _, host := range d.ghRegistry.Hosts() {
		if d.stopping() {
			break
		}
		client, ok := d.ghRegistry.Get(host)
		if !ok {
			continue
		}
		observedAt := time.Now()
		prs, err := client.FetchAll()
		if err != nil {
			d.logf("PR refresh error for %s: %v", host, err)
			if firstErr == nil {
				firstErr = err
			}
			continue
		}
		observedByHost[host] = successfulPRObservation{prs: prs, observedAt: observedAt}
	}

	var currentPRs []*protocol.PR
	var saveErr error
	if !d.life.Do("doRefreshPRs", func() {
		currentPRs, saveErr = d.saveObservedPRs(observedByHost)
	}) {
		return errDaemonStopping
	}

	if saveErr == nil {
		d.logf("PR refresh: %d PRs fetched", len(currentPRs))
	}
	for host, observation := range observedByHost {
		d.observeGitHubReviewRequests(host, observation.prs, observation.observedAt)
	}
	if saveErr != nil {
		return fmt.Errorf("saving PR refresh: %w", saveErr)
	}

	if len(observedByHost) == 0 && firstErr != nil {
		return fmt.Errorf("failed to fetch PRs: %w", firstErr)
	}
	return nil
}

func (d *Daemon) fetchPRDetailsImmediate(prID string) {
	if !d.githubAvailable() {
		return
	}

	pr := d.store.GetPR(prID)
	if pr == nil {
		return
	}

	if pr.Muted {
		return
	}
	repoState := d.store.GetRepoState(pr.Repo)
	if repoState != nil && repoState.Muted {
		return
	}

	host := pr.Host
	if host == "" {
		if parsedHost, _, _, err := protocol.ParsePRID(pr.ID); err == nil {
			host = parsedHost
		}
	}
	if host == "" {
		return
	}

	client, ok := d.ghRegistry.Get(host)
	if !ok {
		d.logf("Immediate fetch: no client for host %s", host)
		return
	}

	if limited, resetAt := client.IsRateLimited("core"); limited {
		d.logf("Immediate fetch skipped for %s: rate limited until %v", prID, resetAt)
		return
	}

	d.store.SetPRHot(prID)

	changed, err := d.fetchPRDetails(client, prID, pr.Repo, pr.Number)
	if err != nil {
		if errors.Is(err, github.ErrRateLimited) {
			d.logf("Immediate fetch for %s: rate limited", prID)
			if info := client.GetRateLimit("core"); info != nil {
				d.broadcastRateLimited("core", info.ResetAt)
			}
			return
		}
		d.logf("Immediate fetch failed for %s: %v", prID, err)
		return
	}

	if changed {
		d.publishFact(FactPRDetailsChanged, prID, nil)
	}
	d.logf("Immediate fetch complete for %s (heat=hot)", prID)
}

func (d *Daemon) monitorBranches() {
	d.logf("Branch monitoring started (%s interval)", branchMonitorInterval)

	check := func() { d.life.Do("monitorBranches", d.checkAllBranches) }
	check()
	d.every(branchMonitorTimer, branchMonitorInterval, check)
}

const branchMonitorTimer stepclock.Name = "daemon-branch-monitor"

func (d *Daemon) checkAllBranches() {
	d.coalesceSnapshots(func() {
		for _, monitor := range d.monitors().each() {
			monitor.CheckBranch()
		}
	})
}

func (d *Daemon) publishSessionsReconciled(report workerReconcileReport) {
	if !report.Changed {
		return
	}
	facts := make([]bus.Event, len(report.ChangedSessionIDs))
	for i, sessionID := range report.ChangedSessionIDs {
		facts[i] = bus.Event{Name: FactSessionReconciled, Subject: sessionID}
	}
	d.publishFacts(facts)
}

func (d *Daemon) projectSessionsUpdated() {
	d.projectSnapshot(snapshotSessions, func() {
		if d.store == nil || d.wsHub == nil {
			return
		}
		all := d.sessionsForBroadcast(d.store.List(""))
		outpost := d.enrollmentStatus().IsOutpost()
		const machineScope = "\x00machine"
		d.wsHub.PublishPerScope(func(client *wsClient) string {
			if outpost || client.machineLink {
				return machineScope
			}
			return client.selectedProfile()
		}, func(scope string) (any, bool) {
			return &protocol.WebSocketEvent{
				Event:    protocol.EventSessionsUpdated,
				Sessions: d.filterSessionsForProfile(all, scope, scope == machineScope),
			}, true
		})
	})
}

func (d *Daemon) handleHealth(w http.ResponseWriter, r *http.Request) {
	sessions := d.store.List("")
	prs := d.store.ListPRs("")
	dataDir, socketPath, routingPathError := healthRoutingPaths()
	status := "starting"
	select {
	case <-d.Started():
		status = "ok"
	default:
	}

	health := map[string]interface{}{
		"status":             status,
		"version":            buildinfo.Version,
		"build_time":         buildinfo.BuildTime,
		"protocol":           protocol.ProtocolVersion,
		"source_fingerprint": buildinfo.SourceFingerprint,
		"git_commit":         buildinfo.GitCommit,
		"daemon_instance_id": d.daemonInstanceID,
		"machine_id":         d.store.MachineID(),
		"relays":             d.dialsHome(),
		"sessions":           len(sessions),
		"prs":                len(prs),
		"ws_clients":         d.wsHub.ClientCount(),
		"github_available":   d.githubAvailable(),
		"github_polling_off": gitHubPollingOffReason(),
		"instance":           config.InstanceLabel(),
		"data_dir":           dataDir,
		"socket_path":        socketPath,
		"port":               config.WSPort(),
		"headless_tasks":     headless.Describe(),
	}
	if routingPathError != "" {
		health["routing_path_error"] = routingPathError
	}
	if d.dialsHome() {
		health["home"] = d.relayedHomeName()
	}

	setNoStoreHeaders(w.Header())
	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(health)
}

func healthRoutingPaths() (dataDir, socketPath, routingPathError string) {
	rawDataDir := config.DataDir()
	rawSocketPath := config.SocketPath()
	dataDir, dataErr := config.CanonicalRuntimePath(rawDataDir)
	if dataErr != nil {
		dataDir = rawDataDir
	}
	socketPath, socketErr := config.CanonicalRuntimePath(rawSocketPath)
	if socketErr != nil {
		socketPath = rawSocketPath
	}
	if dataErr != nil || socketErr != nil {
		routingPathError = fmt.Sprintf("data_dir: %v; socket_path: %v", dataErr, socketErr)
	}
	return dataDir, socketPath, routingPathError
}
