package daemon

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/store"
)

func headlessScratchCwd() (string, error) {
	dir := filepath.Join(config.DataDir(), "headless-cwd")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	return dir, nil
}

func (d *Daemon) jobQueueRef() *jobs.Runner {
	d.jobQueueMu.RLock()
	defer d.jobQueueMu.RUnlock()
	return d.jobQueue
}

func (d *Daemon) setJobQueue(runner *jobs.Runner) {
	d.jobQueueMu.Lock()
	d.jobQueue = runner
	d.jobQueueMu.Unlock()
}

type jobQueueRole int

const (
	jobQueueStopped jobQueueRole = iota
	jobQueueOutpost
	jobQueueHome
)

func (d *Daemon) jobQueueRole() jobQueueRole {
	switch {
	case d.home.IdleReason() != "":
		return jobQueueStopped
	case d.home.Active():
		return jobQueueHome
	}
	return jobQueueOutpost
}

func (d *Daemon) refreshJobQueueRole() {
	select {
	case d.jobQueueRoleChanged <- nil:
	default:
	}
}

func (d *Daemon) settleJobQueueRole() {
	settled := make(chan struct{})
	select {
	case d.jobQueueRoleChanged <- settled:
	case <-d.life.Done():
		return
	}
	select {
	case <-settled:
	case <-d.life.Done():
	}
}

func (d *Daemon) startJobQueueAs(role jobQueueRole) error {
	if role == jobQueueStopped {
		return nil
	}
	return d.startJobQueue(role == jobQueueHome)
}

func (d *Daemon) stopJobQueue() {
	if queue := d.jobQueueRef(); queue != nil {
		queue.Stop()
	}
}

func (d *Daemon) startJobQueue(home bool) error {
	var queueStore jobs.Store
	var sqlQueue *store.JobStore
	if d.store != nil {
		sqlQueue = d.newSQLJobStore()
		queueStore = sqlQueue
	}

	if home {
		d.importLegacyTasks()
	}
	opts := jobs.Options{Log: d.logf, Store: queueStore, Clock: d.clock}
	runner := jobs.New(opts)
	if !runner.Disabled() {
		if err := d.registerTaskWithFailureRenderer(
			runner,
			sessionTitleKind,
			d.sessionTitleHandler,
			jobs.HandlerConfig{Timeout: sessionTitleTimeout}, d.renderSessionTitleFailure,
		); err != nil {
			d.logf("session title: register session_title: %v", err)
		}
		d.registerHarnessCrons(runner)
		d.registerWorktreeSweepCron(runner)
		d.registerNativeBuildCachePrune(runner)
		d.registerAutomationRetentionCron(runner)
		if err := runner.RegisterCron(
			analyticsPruneKind,
			analyticsPruneInterval,
			d.analyticsPruneHandler,
			jobs.HandlerConfig{Timeout: analyticsPruneTimeout},
		); err != nil {
			d.logf("analytics: register outbox prune tick: %v", err)
		}
		if err := runner.RegisterCron(
			analyticsSampleKind,
			analyticsSampleInterval,
			d.analyticsSampleHandler,
			jobs.HandlerConfig{Timeout: analyticsSampleTimeout},
		); err != nil {
			d.logf("analytics: register resource sample tick: %v", err)
		}
		if err := runner.RegisterCron(
			analyticsForwardKind,
			analyticsShipInterval,
			d.analyticsForwardHandler,
			jobs.HandlerConfig{Timeout: analyticsForwardTimeout},
		); err != nil {
			d.logf("analytics: register forward tick: %v", err)
		}
	}
	if !runner.Disabled() && home {
		if err := runner.RegisterCron(
			modelCallLogPruneKind,
			modelCallLogPruneInterval,
			d.modelCallLogPruneHandler,
			jobs.HandlerConfig{Timeout: modelCallLogPruneTimeout},
		); err != nil {
			d.logf("model call log: register prune tick: %v", err)
		}

		if err := d.registerTaskWithFailureRenderer(
			runner,
			sessionActivityKind,
			d.sessionActivityHandler,
			jobs.HandlerConfig{
				Timeout:       sessionActivityTimeout,
				MaxConcurrent: sessionActivityConcurrency,
			}, d.renderSessionActivityFailure,
		); err != nil {
			d.logf("session activity: register session_activity: %v", err)
		}
		if err := runner.RegisterCron(
			sessionActivityScanKind,
			sessionActivityScanInterval,
			d.sessionActivityScanHandler,
			jobs.HandlerConfig{Timeout: sessionActivityScanTimeout},
		); err != nil {
			d.logf("session activity: register scan tick: %v", err)
		}
		if age := d.busPinAlarmAge(); age > 0 {
			if err := runner.RegisterCron(
				busPinAlarmKind,
				busPinAlarmInterval(age),
				d.busPinAlarmHandler,
				jobs.HandlerConfig{Timeout: busPinAlarmTimeout},
			); err != nil {
				d.logf("bus: register retention-pin alarm tick: %v", err)
			}
		}
		if err := runner.RegisterCron(
			analyticsShipKind,
			analyticsShipInterval,
			d.analyticsShipHandler,
			jobs.HandlerConfig{Timeout: analyticsShipTimeout},
		); err != nil {
			d.logf("analytics: register upload tick: %v", err)
		}
		if err := runner.RegisterCron(
			askRepliesForgetKind,
			askRepliesForgetInterval,
			d.askRepliesForgetHandler,
			jobs.HandlerConfig{Timeout: askRepliesForgetTimeout},
		); err != nil {
			d.logf("asks: register reply forget tick: %v", err)
		}
		if err := runner.RegisterCron(
			ventsPruneKind,
			ventsPruneInterval,
			d.ventsPruneHandler,
			jobs.HandlerConfig{Timeout: ventsPruneTimeout},
		); err != nil {
			d.logf("vents: register prune tick: %v", err)
		}
		d.registerSessionPullRequestRefreshCron(runner)
		d.registerConversationKeepCron(runner)
		d.registerSeedWaitDeadlineCron(runner)
		d.registerAskDefaultCron(runner)
		if err := runner.RegisterCron(
			automationScheduleKind,
			automationScheduleInterval(),
			d.automationScheduleHandler,
			jobs.HandlerConfig{Timeout: automationScheduleTickTimeout},
		); err != nil {
			d.logf("automation schedule: register tick: %v", err)
		}
	}
	type knownJobOwnership struct {
		profiles     []string
		profileOwned bool
	}
	var knownJobProfilesMu sync.Mutex
	knownJobProfiles := map[string]knownJobOwnership{}
	runner.OnChange(func(jobID string) {
		var profiles []string
		var profileOwned bool
		if job, err := runner.Get(jobID); err == nil && job != nil {
			profileOwned = isProfileOwnedJob(job)
			profiles = d.jobTargetProfiles(job)
			knownJobProfilesMu.Lock()
			if job.State == jobs.StateDone {
				if cached, ok := knownJobProfiles[jobID]; ok {
					if len(profiles) == 0 {
						profiles = cached.profiles
					}
					profileOwned = profileOwned || cached.profileOwned
					delete(knownJobProfiles, jobID)
				}
			} else if profileOwned {
				if len(profiles) == 0 {
					if cached, ok := knownJobProfiles[jobID]; ok {
						profiles = cached.profiles
					}
				}
				knownJobProfiles[jobID] = knownJobOwnership{
					profiles:     profiles,
					profileOwned: true,
				}
			}
			knownJobProfilesMu.Unlock()
		} else {
			knownJobProfilesMu.Lock()
			if cached, ok := knownJobProfiles[jobID]; ok {
				profiles = cached.profiles
				profileOwned = cached.profileOwned
				delete(knownJobProfiles, jobID)
			}
			knownJobProfilesMu.Unlock()
		}
		var payload any
		if len(profiles) > 0 || profileOwned {
			payload = taskChangedPayload{Profiles: profiles, ProfileOwned: profileOwned}
		}
		d.publishFact(FactTaskChanged, jobID, payload)
	})
	runner.OnTerminalFailure(func(j *jobs.Job) {
		d.notifyTaskTerminalFailure(j)
	})
	runner.OnSuccess(d.resolveTaskFailure)
	if !home && sqlQueue != nil {
		sqlQueue.OnlyKinds(runner.RegisteredKinds())
	}
	if existing, err := runner.List(); err == nil {
		knownJobProfilesMu.Lock()
		for _, job := range existing {
			if job == nil || job.State == jobs.StateDone || !isProfileOwnedJob(job) {
				continue
			}
			knownJobProfiles[job.ID] = knownJobOwnership{
				profiles:     d.jobTargetProfiles(job),
				profileOwned: true,
			}
		}
		knownJobProfilesMu.Unlock()
	}
	if err := runner.Start(); err != nil {
		return fmt.Errorf("start background jobs: %w", err)
	}
	d.setJobQueue(runner)
	d.enqueueHarnessCronsOnStart(runner)
	if !home {
		return nil
	}
	if _, err := runner.Enqueue(conversationKeepKind+"_tick", jobs.EnqueueOptions{UniqueKey: jobs.CronKey, RunNow: true}); err != nil {
		d.logf("conversation keep: enqueue startup: %v", err)
	}
	d.settleHarvestConditions()
	d.settleSeedWaits()
	return nil
}

type harnessCron struct {
	kind       string
	interval   time.Duration
	handler    jobs.HandlerFunc
	runOnStart bool
}

func (d *Daemon) registerHarnessCron(c harnessCron) {
	d.harnessCrons = append(d.harnessCrons, c)
}

func (d *Daemon) registerHarnessCrons(runner *jobs.Runner) {
	for _, c := range d.harnessCrons {
		if err := runner.RegisterCron(c.kind, c.interval, c.handler, jobs.HandlerConfig{}); err != nil {
			d.logf("background jobs: register %s: %v", c.kind, err)
		}
	}
}

func (d *Daemon) enqueueHarnessCronsOnStart(runner *jobs.Runner) {
	for _, c := range d.harnessCrons {
		if !c.runOnStart {
			continue
		}
		if _, err := runner.Enqueue(c.kind, jobs.EnqueueOptions{UniqueKey: jobs.CronKey, RunNow: true}); err != nil {
			d.logf("background jobs: queue %s at start: %v", c.kind, err)
		}
	}
}

func ensureJSONEOF(decoder *json.Decoder) error {
	var trailing any
	if err := decoder.Decode(&trailing); errors.Is(err, io.EOF) {
		return nil
	} else if err != nil {
		return err
	}
	return errors.New("unexpected trailing JSON")
}
