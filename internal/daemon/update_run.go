package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/selfupdate"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

const (
	notificationKindUpdateRequest = "update_requested"
	notificationActionUpdate      = "start_update"
	notificationActionDecline     = "decline_update"
	updateNoticeSource            = "self-update"
)

type updateRuns struct {
	mu sync.Mutex
}

func updateRunToProtocol(run *store.UpdateRun) *protocol.UpdateRun {
	if run == nil {
		return nil
	}
	wire := &protocol.UpdateRun{
		ID:          run.ID,
		CreatedAt:   protocol.Ptr(run.CreatedAt.UTC().Format("2006-01-02T15:04:05.000Z07:00")),
		TargetBuild: run.TargetBuild,
		InstallKind: run.InstallKind,
		Phase:       protocol.UpdatePhase(run.Phase),
		LogPath:     run.LogPath,
		Requesters:  run.Requesters,
		Outposts:    make([]protocol.UpdateOutpostProgress, 0, len(run.Outposts)),
	}
	for _, outpost := range run.Outposts {
		progress := protocol.UpdateOutpostProgress{ID: outpost.ID, Name: outpost.Name, State: protocol.UpdateOutpostState(outpost.State)}
		if outpost.Role != "" {
			progress.Role = protocol.Ptr(protocol.UpdateMachineRole(outpost.Role))
		}
		if outpost.Detail != "" {
			progress.Detail = protocol.Ptr(outpost.Detail)
		}
		if outpost.Build != "" {
			progress.Build = protocol.Ptr(outpost.Build)
		}
		if outpost.Reason != "" {
			progress.Reason = protocol.Ptr(protocol.UpdateFailureReason(outpost.Reason))
		}
		if outpost.Action != "" {
			progress.Action = protocol.Ptr(outpost.Action)
		}
		wire.Outposts = append(wire.Outposts, progress)
	}
	if wire.Requesters == nil {
		wire.Requesters = []string{}
	}
	if run.Outcome != "" {
		wire.Outcome = protocol.Ptr(run.Outcome)
	}
	return wire
}

func (d *Daemon) latestUpdateRun() *store.UpdateRun {
	run, err := d.store.LatestUpdateRun()
	if err != nil {
		d.logf("update run: %v", err)
		return nil
	}
	return run
}

// latestUpdateRunForApp leaves out an update of the home that ended before the home last answered this machine,
// since the home's own run tells the rest.
func (d *Daemon) latestUpdateRunForApp() *protocol.UpdateRun {
	run := d.latestUpdateRun()
	if run != nil && run.InstallKind == installKindHome && !run.Open() {
		if shared, ok := d.readSharedBuild(); ok && shared.At.After(run.FinishedAt) {
			return nil
		}
	}
	return updateRunToProtocol(run)
}

func (d *Daemon) projectUpdateRun() {
	if !d.wsHub.hasClients() {
		return
	}
	run := d.latestUpdateRunForApp()
	if run == nil {
		return
	}
	d.wsHub.BroadcastValue(protocol.UpdateChangedMessage{Event: protocol.EventUpdateChanged, Run: *run})
}

func (d *Daemon) updatePlan() (selfupdate.Plan, error) {
	return selfupdate.NewPlan(d.ownInstall(), d.dataRoot, config.InstanceOriginWorktree(d.dataRoot))
}

// ownInstall is how this machine's own attn was installed. A machine that dials its home installs its own build
// as the install it is, though the home counts it an outpost.
func (d *Daemon) ownInstall() selfupdate.Install {
	install := d.install()
	if d.dialsHome() {
		install.Facts.Enrolled = false
		install = selfupdate.Detect(install.Facts)
	}
	return install
}

// updateBuilder is the machine that builds this home's update, or "" when this home builds its own or cannot update,
// as err says. A source build this home cannot plan is one that a machine dialing it built and pushed, and only such
// a machine can build the fleet's next one: via, the machine relaying the user's app, else one that dials and is
// reachable, else one that dials.
func (d *Daemon) updateBuilder(via string) (string, error) {
	_, err := d.updatePlan()
	if err == nil || buildinfo.Channel != "source" {
		return "", err
	}
	if via != "" {
		return via, nil
	}
	machines, listErr := d.store.ListOutposts()
	if listErr != nil {
		return "", errors.Join(err, listErr)
	}
	builder := ""
	for _, machine := range machines {
		if !machine.Reverse() {
			continue
		}
		if _, _, unreachable := d.outpostConn(machine.ID); unreachable == nil {
			return machine.ID, nil
		}
		builder = cmp.Or(builder, machine.ID)
	}
	if builder == "" {
		return "", err
	}
	return builder, nil
}

func (d *Daemon) handleUpdateRequest(conn net.Conn, msg *protocol.UpdateRequestMessage) {
	if _, err := d.updateBuilder(""); err != nil {
		d.sendError(conn, err.Error())
		return
	}
	caller := protocol.SessionID(protocol.Deref(msg.CallerSessionID))
	profile, err := d.resolveGardenProfile(caller, protocol.Deref(msg.ProfileID), "")
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	result, err := d.requestUpdate(profile.ID, string(caller), protocol.Deref(msg.Reason))
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, UpdateRequestResult: result})
}

func (d *Daemon) requestUpdate(profileID, requester, reason string) (*protocol.UpdateRequestResult, error) {
	d.updateRuns.mu.Lock()
	defer d.updateRuns.mu.Unlock()
	now := time.Now()
	request := store.UpdateRequest{ID: uuid.NewString(), ProfileID: profileID, Requester: requester, Reason: reason}
	if run := d.latestUpdateRun(); run != nil && run.Open() {
		if err := d.store.AddUpdateRequest(request, store.UpdateRequestStarted, run.ID, now); err != nil {
			return nil, err
		}
		d.publishFact(FactUpdateChanged, run.ID, nil)
		joined := d.latestUpdateRun()
		return &protocol.UpdateRequestResult{RequestID: request.ID, JoinedRun: updateRunToProtocol(joined)}, nil
	}
	pending, err := d.store.PendingUpdateRequests()
	if err != nil {
		return nil, err
	}
	pending = updateRequestsOfProfile(pending, profileID)
	if err := d.resolveRequestNotifications(pending); err != nil {
		return nil, err
	}
	note, created, err := d.store.EnsureNotification(store.NotificationRecord{
		ID:       notificationKindUpdateRequest + ":" + request.ID,
		Kind:     notificationKindUpdateRequest,
		Severity: store.NotificationInfo,
		Title:    "Update attn?",
		Body:     "An agent asked to update attn.",
		Trigger:  updateRequestTrigger(append(pending, request)),
		Impact:   "Update installs the new attn and restarts it. Your agents keep running.",
		Actions: []store.NotificationAction{
			{Kind: notificationActionUpdate, Label: "Update", TargetID: protocol.SessionID(request.ID)},
			{Kind: notificationActionDecline, Label: "Decline", TargetID: protocol.SessionID(request.ID)},
		},
		SourceKind: "update",
		SourceID:   request.ID,
		ProfileID:  profileID,
	}, now, FactNotificationCreated)
	if err != nil {
		return nil, err
	}
	request.NotificationID = note.ID
	if err := d.store.AddUpdateRequest(request, store.UpdateRequestPending, "", now); err != nil {
		return nil, err
	}
	if created {
		d.announceCommitted()
	}
	return &protocol.UpdateRequestResult{RequestID: request.ID}, nil
}

func updateRequestsOfProfile(requests []store.UpdateRequest, profileID string) []store.UpdateRequest {
	var inProfile []store.UpdateRequest
	for _, request := range requests {
		if request.ProfileID == profileID {
			inProfile = append(inProfile, request)
		}
	}
	return inProfile
}

func updateRequestTrigger(requests []store.UpdateRequest) string {
	lines := make([]string, len(requests))
	for i, request := range requests {
		lines[i] = "An agent asked to update attn."
		if request.Reason != "" {
			lines[i] = "An agent asked to update attn: " + request.Reason
		}
	}
	return strings.Join(lines, "\n")
}

func (d *Daemon) handleStartUpdate(client *wsClient, msg *protocol.StartUpdateMessage) {
	answer := func(run *protocol.UpdateRun, err error) {
		result := protocol.StartUpdateResultMessage{Event: protocol.EventStartUpdateResult, RequestID: msg.RequestID, Success: err == nil, Run: run}
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		}
		d.sendToClient(client, result)
	}
	if machine, _ := d.updateBuilder(client.relayedFrom()); machine != "" {
		d.life.Go("updateFromSource", func() { answer(d.askToUpdateFromSource(machine, msg.WithoutOutposts)) })
		return
	}
	run, err := d.startUpdate(msg.WithoutOutposts, protocol.Deref(msg.StagedDir))
	answer(updateRunToProtocol(run), err)
}

// askToUpdateFromSource has machine run the update and answers its run. The agents that asked for an update join
// this home's run once machine stages its outposts (stageFleet), which closes their notification; until then a run
// that fails on machine leaves their request open for the next.
func (d *Daemon) askToUpdateFromSource(machine string, without []string) (*protocol.UpdateRun, error) {
	run, err := Call[protocol.UpdateRun](d.life.Context(), d.router(), protocol.UpdateFromSourceMessage{Cmd: protocol.CmdUpdateFromSource, Host: machine, WithoutOutposts: without})
	if rejected := (*bridge.CallRejected)(nil); errors.As(err, &rejected) {
		return nil, fmt.Errorf("%s: %s", d.outpostName(machine), rejected.Reason)
	}
	if err != nil {
		return nil, fmt.Errorf("%s: %w", d.outpostName(machine), err)
	}
	return &run, nil
}

func (d *Daemon) handleStartStagedUpdate(conn net.Conn, msg *protocol.StartUpdateMessage) {
	if protocol.Deref(msg.StagedDir) == "" {
		d.sendError(conn, "only the attn app can start an update that gets its own build; run `attn update request` to ask the user")
		return
	}
	run, err := d.startUpdate(msg.WithoutOutposts, *msg.StagedDir)
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, UpdateRun: updateRunToProtocol(run)})
}

// startUpdate gets the build first, unless stagedDir already holds one.
func (d *Daemon) startUpdate(without []string, stagedDir string) (*store.UpdateRun, error) {
	switch {
	case stagedDir != "":
		return d.startRun(without, func() (selfupdate.Plan, error) { return d.stagedPlan(stagedDir) })
	case d.dialsHome():
		return d.startManualHomeUpdate()
	default:
		return d.startRun(without, d.updatePlan)
	}
}

// updateFromSource runs on a machine that dials its home, for the app it relays there: it builds this machine's
// newest source, and its run brings the home and the home's outposts to that build before it installs it here.
func (d *Daemon) updateFromSource(_ context.Context, msg protocol.UpdateFromSourceMessage) (protocol.UpdateRun, error) {
	if !d.dialsHome() {
		return protocol.UpdateRun{}, errors.New("this machine does not dial its home, so the home updates itself")
	}
	run, err := d.startRun(msg.WithoutOutposts, d.updatePlan)
	if err != nil {
		return protocol.UpdateRun{}, err
	}
	return *updateRunToProtocol(run), nil
}

// startRun joins the open run, or starts one with the plan it makes.
func (d *Daemon) startRun(without []string, makePlan func() (selfupdate.Plan, error)) (*store.UpdateRun, error) {
	d.updateRuns.mu.Lock()
	defer d.updateRuns.mu.Unlock()
	if run := d.latestUpdateRun(); run != nil && run.Open() {
		if err := d.attachPendingRequests(run.ID); err != nil {
			return nil, err
		}
		return d.latestUpdateRun(), nil
	}
	plan, err := makePlan()
	if err != nil {
		return nil, err
	}
	run, err := d.createUpdateRun(string(plan.Kind))
	if err != nil {
		return nil, err
	}
	if err := d.attachPendingRequests(run.ID); err != nil {
		return nil, err
	}
	d.publishFact(FactUpdateChanged, run.ID, nil)
	d.life.Go("runUpdate", func() { d.runUpdate(run, plan, without) })
	return d.latestUpdateRun(), nil
}

func (d *Daemon) createUpdateRun(kind string) (store.UpdateRun, error) {
	logDir := filepath.Join(d.dataRoot, "update-logs")
	if err := os.MkdirAll(logDir, 0o700); err != nil {
		return store.UpdateRun{}, fmt.Errorf("create the update log folder %s: %w", logDir, err)
	}
	id := uuid.NewString()
	return d.store.CreateUpdateRun(id, kind, string(protocol.UpdatePhasePreparing), filepath.Join(logDir, id+".log"), time.Now())
}

// stagedPlan refuses a tree whose daemon is the build this daemon is, as after a change to the app alone: its
// outposts have nothing to stage, and make installs the tree itself.
func (d *Daemon) stagedPlan(stagedDir string) (selfupdate.Plan, error) {
	plan, err := selfupdate.NewStagedPlan(d.ownInstall(), stagedDir)
	if err != nil {
		return plan, err
	}
	staged, err := selfupdate.ReadStagedBuild(d.life.Context(), plan.StagedDaemon())
	if err != nil {
		return plan, err
	}
	target := bridge.Build{Version: staged.Version, SourceFingerprint: staged.SourceFingerprint, ProtocolVersion: staged.ProtocolVersion}
	if running := d.bridgeIdentity().Build; target.String() == running.String() {
		return plan, fmt.Errorf("the staged daemon is the build attn already runs, %s", running)
	}
	return plan, nil
}

func (d *Daemon) attachPendingRequests(runID string) error {
	pending, err := d.store.PendingUpdateRequests()
	if err != nil {
		return err
	}
	if err := d.resolveRequestNotifications(pending); err != nil {
		return err
	}
	return d.store.AttachPendingUpdateRequests(runID)
}

func (d *Daemon) resolveRequestNotifications(requests []store.UpdateRequest) error {
	seen := map[string]bool{}
	for _, request := range requests {
		if request.NotificationID == "" || seen[request.NotificationID] {
			continue
		}
		seen[request.NotificationID] = true
		resolved, err := d.store.ResolveNotification(request.NotificationID, time.Now(), FactNotificationRead)
		if err != nil {
			return err
		}
		if resolved {
			d.announceCommitted()
		}
	}
	return nil
}

func (d *Daemon) handleDeclineUpdate(client *wsClient, msg *protocol.DeclineUpdateMessage) {
	result := protocol.DeclineUpdateResultMessage{Event: protocol.EventDeclineUpdateResult, RequestID: msg.RequestID, Success: true}
	if err := d.declineUpdate(msg.UpdateRequestID); err != nil {
		result.Success = false
		result.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, result)
}

func (d *Daemon) declineUpdate(requestID string) error {
	d.updateRuns.mu.Lock()
	defer d.updateRuns.mu.Unlock()
	pending, err := d.store.PendingUpdateRequests()
	if err != nil {
		return err
	}
	index := slices.IndexFunc(pending, func(request store.UpdateRequest) bool { return request.ID == requestID })
	if index < 0 {
		return nil
	}
	profileID := pending[index].ProfileID
	declined := updateRequestsOfProfile(pending, profileID)
	if err := d.resolveRequestNotifications(declined); err != nil {
		return err
	}
	if err := d.store.DeclinePendingUpdateRequests(profileID); err != nil {
		return err
	}
	for _, request := range declined {
		d.tellRequester(request.Requester, "update-declined/"+request.ID, "The user declined your request to update attn.")
	}
	return nil
}

func (d *Daemon) tellRequester(requester, id, text string) {
	if requester == "" {
		return
	}
	if _, err := d.sendToInbox(inbox.Item{ID: id, To: who.ToSession(protocol.SessionID(requester)), Kind: inbox.Notice, Source: updateNoticeSource, Hint: "attn update", Text: text}); err != nil {
		d.logf("update run: tell %s: %v", requester, err)
	}
}

func (d *Daemon) setUpdatePhase(run store.UpdateRun, phase protocol.UpdatePhase) {
	d.logf("update run %s: %s", run.ID, phase)
	if err := d.store.SetUpdateRunPhase(run.ID, string(phase)); err != nil {
		d.logf("update run %s: set phase %s: %v", run.ID, phase, err)
	}
	d.publishFact(FactUpdateChanged, run.ID, nil)
}

func (d *Daemon) finishUpdateRunLocked(run store.UpdateRun, phase protocol.UpdatePhase, outcome string) (requesters []string, err error) {
	d.logf("update run %s %s: %s", run.ID, phase, outcome)
	err = d.store.FinishUpdateRun(run.ID, string(phase), outcome, time.Now())
	requesters = run.Requesters
	if latest := d.latestUpdateRun(); latest != nil && latest.ID == run.ID {
		requesters = latest.Requesters
	}
	return requesters, err
}

func (d *Daemon) notifyUpdateRunFinished(run store.UpdateRun, requesters []string, outcome string, err error) {
	if err != nil {
		d.logf("update run %s: finish: %v", run.ID, err)
	}
	d.publishFact(FactUpdateChanged, run.ID, nil)
	for _, requester := range requesters {
		d.tellRequester(requester, "update-run/"+run.ID+"/"+requester, "attn update finished: "+outcome)
	}
	pausepoint.At(pausepoint.UpdateRunFinished)
}

func (d *Daemon) finishUpdateRun(run store.UpdateRun, phase protocol.UpdatePhase, outcome string) {
	d.updateRuns.mu.Lock()
	requesters, err := d.finishUpdateRunLocked(run, phase, outcome)
	d.updateRuns.mu.Unlock()
	d.notifyUpdateRunFinished(run, requesters, outcome, err)
}

func (d *Daemon) failUpdateRun(run store.UpdateRun, cause string) {
	_ = os.Remove(selfupdate.RestartMarkerPath(d.dataRoot))
	d.withdrawOutpostNotices(run)
	d.finishUpdateRun(run, protocol.UpdatePhaseFailed, fmt.Sprintf("%s. Log: %s", strings.TrimSuffix(cause, "."), run.LogPath))
}

func (d *Daemon) updateEnvironment(plan selfupdate.Plan) []string {
	env := pty.MergeEnvironment(os.Environ(), d.latestLoginEnv())
	return append(env, "REPOSITORY_PATH="+plan.Repository)
}

func (d *Daemon) runUpdate(run store.UpdateRun, plan selfupdate.Plan, without []string) {
	log, err := os.OpenFile(run.LogPath, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o600)
	if err != nil {
		d.failUpdateRun(run, fmt.Sprintf("could not open the build log: %v", err))
		return
	}
	defer log.Close()
	ctx := d.life.Context()
	env := d.updateEnvironment(plan)
	if finished := d.getUpdateBuild(ctx, run, plan, env, log); finished {
		return
	}
	staged, err := selfupdate.ReadStagedBuild(ctx, plan.StagedDaemon())
	if err != nil {
		d.failUpdateRun(run, err.Error())
		return
	}
	target := bridge.Build{Version: staged.Version, SourceFingerprint: staged.SourceFingerprint, ProtocolVersion: staged.ProtocolVersion}
	run.TargetBuild = target.String()
	if running := d.bridgeIdentity().Build.String(); run.TargetBuild == running {
		d.finishUpdateRun(run, protocol.UpdatePhaseDone, "Already running "+running+".")
		return
	}
	if err := d.store.SetUpdateRunTarget(run.ID, run.TargetBuild); err != nil {
		d.failUpdateRun(run, err.Error())
		return
	}
	if err := selfupdate.CheckDatabase(ctx, plan.StagedDaemon(), config.DBPath(), target); err != nil {
		d.failUpdateRun(run, err.Error())
		return
	}
	d.setUpdatePhase(run, protocol.UpdatePhaseStaging)
	limit := selfupdate.BuildTimeoutFromEnv()
	staging, cancelStaging := context.WithTimeout(ctx, limit)
	defer cancelStaging()
	var home *stagedHome
	var homeRow store.UpdateRunOutpost
	var failed []string
	if d.dialsHome() {
		var err error
		if home, homeRow, err = d.stageHomeForRun(staging, run, target, without); err != nil {
			failed = []string{homeRow.Name + ": " + err.Error()}
		}
	} else {
		failed = d.stageOutposts(staging, run, target, without, "")
	}
	if len(failed) > 0 {
		cause := "could not stage " + strings.Join(failed, "; ") + ". attn did not restart"
		if errors.Is(staging.Err(), context.DeadlineExceeded) {
			cause = fmt.Sprintf("staging did not finish within its %s limit (%s). attn did not restart", limit, selfupdate.BuildTimeoutEnv)
		}
		d.failUpdateRun(run, cause)
		return
	}
	pausepoint.At(pausepoint.UpdateOutpostsStaged)
	d.noticeOutposts(ctx, run, target)
	d.setUpdatePhase(run, protocol.UpdatePhaseApplying)
	if home != nil {
		homeRow.State, homeRow.Detail = store.UpdateOutpostSwitching, "restarts on the build at this machine's next dial"
		d.setUpdateRow(run, homeRow)
		if err := d.switchHomeBinaries(ctx, *home); err != nil {
			d.setUpdateRow(run, failedRow(homeRow, err))
			d.failUpdateRun(run, fmt.Sprintf("could not switch %s: %v. attn did not restart", homeRow.Name, err))
			return
		}
	}
	if err := d.startUpdateHelper(run, plan, env, log); err != nil {
		d.failUpdateRun(run, err.Error())
	}
}

// getUpdateBuild puts the build in the plan's folder. It reports true when the
// run has already finished, failed or with nothing to do.
func (d *Daemon) getUpdateBuild(ctx context.Context, run store.UpdateRun, plan selfupdate.Plan, env []string, log *os.File) bool {
	limit := selfupdate.BuildTimeoutFromEnv()
	limited, cancel := context.WithTimeout(ctx, limit)
	defer cancel()
	fail := func(what string, err error) bool {
		if errors.Is(limited.Err(), context.DeadlineExceeded) {
			d.failUpdateRun(run, fmt.Sprintf("the %s did not finish within its %s limit (%s)", what, limit, selfupdate.BuildTimeoutEnv))
			return true
		}
		d.failUpdateRun(run, err.Error())
		return true
	}
	if plan.Kind == selfupdate.ReleaseApp || plan.Kind == selfupdate.ReleaseBinary {
		latest, newer, err := plan.Download(limited, buildinfo.ReleaseSource, buildinfo.Version, env, log)
		if err != nil {
			return fail("download", err)
		}
		if !newer {
			d.finishUpdateRun(run, protocol.UpdatePhaseDone, "Already on the latest release, "+latest.Version+".")
			return true
		}
		return false
	}
	commit, err := plan.Checkout(ctx, env, log)
	if err != nil {
		d.failUpdateRun(run, err.Error())
		return true
	}
	if commit != "" && !buildinfo.Dirty && buildinfo.GitCommit != "" && strings.HasPrefix(commit, buildinfo.GitCommit) {
		d.finishUpdateRun(run, protocol.UpdatePhaseDone, "Already on the latest commit, "+commit[:9]+".")
		return true
	}
	if err := plan.Build(limited, env, log); err != nil {
		return fail("build", fmt.Errorf("the build failed: %w", err))
	}
	return false
}

func (d *Daemon) startUpdateHelper(run store.UpdateRun, plan selfupdate.Plan, env []string, log *os.File) error {
	args := []string{"_update-apply", "--run", run.ID, "--kind", string(plan.Kind), "--dir", plan.Dir, "--root", plan.Root, "--instance", plan.Instance}
	if plan.Staged() {
		args = append(args, "--staged")
	}
	helper := exec.Command(plan.StagedDaemon(), args...)
	helper.Dir = d.dataRoot
	helper.Env = env
	helper.Stdout = log
	helper.Stderr = log
	helper.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := helper.Start(); err != nil {
		return fmt.Errorf("start the update helper: %w", err)
	}
	d.life.Go("awaitUpdateHelper", func() {
		err := helper.Wait()
		cause := selfupdate.TakeFailure(d.dataRoot, run.ID)
		if cause == "" {
			cause = fmt.Sprintf("the update helper exited without restarting attn: %v", err)
		}
		d.failUpdateRun(run, cause)
	})
	return nil
}

// failRunOfOtherMachines fails a home or fleet run that a restart cut, before a bridge can join it: its work
// belongs to a machine on the other end, which starts it again. A fleet run whose build this daemon now is has
// reached its switch, and reconcileUpdateRun finishes it.
func (d *Daemon) failRunOfOtherMachines() {
	run := d.latestUpdateRun()
	if run == nil || !run.Open() || (run.InstallKind != installKindHome && run.InstallKind != installKindFleet) {
		return
	}
	if run.InstallKind == installKindFleet && run.TargetBuild == d.bridgeIdentity().Build.String() {
		return
	}
	interrupted := fault(string(protocol.UpdateFailureReasonInterrupted), errors.New("attn on this machine restarted before the update finished"))
	for _, row := range run.Outposts {
		if row.State == store.UpdateOutpostDone || row.State == store.UpdateOutpostFailed || row.State == store.UpdateOutpostSkipped {
			continue
		}
		cut := failedRow(row, interrupted)
		switch row.Role {
		case string(protocol.UpdateMachineRoleOutpost):
			cut.Action = actionUpdateOutpost
		case string(protocol.UpdateMachineRoleHome):
			cut.Action = ""
			cut.Detail += "; it shows the home's build once the home answers"
		}
		d.setUpdateRow(*run, cut)
	}
	d.finishUpdateRun(*run, protocol.UpdatePhaseFailed, "the update was interrupted: attn restarted before it finished")
}

// reconcileUpdateRun runs at every start. The run is the helper's only way to
// hand back to a daemon: the build this daemon is decides how the run ended.
func (d *Daemon) reconcileUpdateRun(atStart *store.UpdateRun) {
	_ = os.Remove(selfupdate.RestartMarkerPath(d.dataRoot))
	run := d.latestUpdateRun()
	if run == nil || !run.Open() || atStart == nil || run.ID != atStart.ID {
		return
	}
	running := d.bridgeIdentity().Build.String()
	if run.TargetBuild == "" || run.TargetBuild != running {
		cause := selfupdate.TakeFailure(d.dataRoot, run.ID)
		if cause == "" {
			cause = "the update was interrupted: attn restarted before it finished"
		}
		d.failUpdateRun(*run, cause)
		return
	}
	d.setUpdatePhase(*run, protocol.UpdatePhaseHomeRestarted)
	d.setUpdatePhase(*run, protocol.UpdatePhaseOutposts)
	summary := d.settleMachineRows(*run) + d.switchOutposts(*run)
	d.finishUpdateRun(*run, protocol.UpdatePhaseDone, "attn is now running "+running+"."+summary)
	d.redialHome()
}

// settleMachineRows ends the home and app machine rows of a run this daemon's build reached: a staged one switched
// with this restart, and a home switched for this machine's build is done once it connects on it. A skipped home
// refuses this machine's build at the next dial, which starts its update.
func (d *Daemon) settleMachineRows(run store.UpdateRun) string {
	running := d.bridgeIdentity().Build.String()
	var summary strings.Builder
	for _, row := range run.Outposts {
		if row.Role != store.UpdateRoleHome && row.Role != store.UpdateRoleAppMachine {
			continue
		}
		switch row.State {
		case store.UpdateOutpostStaged:
			row.State, row.Detail, row.Build = store.UpdateOutpostDone, "", running
		case store.UpdateOutpostSwitching:
			if err := d.awaitHomeOnThisBuild(d.life.Context()); err != nil {
				row.Build = running
				row = failedRow(row, err)
				summary.WriteString(" " + row.Name + " switched and did not connect again: " + err.Error() + ".")
			} else {
				row.State, row.Detail, row.Build = store.UpdateOutpostDone, "", running
				summary.WriteString(" " + row.Name + " runs it too.")
			}
		case store.UpdateOutpostSkipped:
			summary.WriteString(" " + row.Name + " was unreachable; this machine updates it once it answers.")
			continue
		default:
			continue
		}
		d.setUpdateRow(run, row)
	}
	return summary.String()
}
