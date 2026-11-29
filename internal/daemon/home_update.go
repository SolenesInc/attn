package daemon

import (
	"bytes"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/outpostbuild"
	"github.com/victorarias/attn/internal/outpostssh"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/selfupdate"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

// installKindHome marks a run in which this app machine pushes its build to its home.
const installKindHome = "home"

// installKindFleet marks a run at the home that brings its outposts to the build an app machine pushed.
const installKindFleet = "fleet"

// rejoinOnNewBuild bounds the wait for a machine to come back on the build it switched to. Measured on an outpost
// (s-wcd4g4 C65): 2.41 s from restart to connected; a home restarts the same way.
const rejoinOnNewBuild = time.Minute

const HomeRejoinTimer stepclock.Name = "home-update-rejoin"

const OutpostRejoinTimer stepclock.Name = "outpost-update-rejoin"

const (
	actionUpdate        = "Update"
	actionUpdateOutpost = "Update outpost"
	rebuildFromWorktree = "build it again from the changed worktree that built it"
)

// sharedBuild is the app machine's one record (plot D5): the build it ran when its bridge to its home last connected.
type sharedBuild struct {
	HomeID string       `json:"home_id"`
	Build  bridge.Build `json:"build"`
	At     time.Time    `json:"at"`
}

func (d *Daemon) sharedBuildPath() string { return filepath.Join(d.dataRoot, "home-shared-build.json") }

func (d *Daemon) readSharedBuild() (sharedBuild, bool) {
	data, err := os.ReadFile(d.sharedBuildPath())
	if err != nil {
		return sharedBuild{}, false
	}
	var record sharedBuild
	if json.Unmarshal(data, &record) != nil {
		return sharedBuild{}, false
	}
	return record, true
}

func (d *Daemon) recordSharedBuild(record sharedBuild) {
	data, err := json.Marshal(record)
	if err == nil {
		err = os.WriteFile(d.sharedBuildPath()+".tmp", data, 0o600)
	}
	if err == nil {
		err = os.Rename(d.sharedBuildPath()+".tmp", d.sharedBuildPath())
	}
	if err != nil {
		d.logf("record the build shared with home %s: %v", record.HomeID, err)
	}
}

func (d *Daemon) forgetSharedBuild() {
	if err := os.Remove(d.sharedBuildPath()); err != nil && !errors.Is(err, os.ErrNotExist) {
		d.logf("forget the build shared with the home: %v", err)
	}
}

// updateFault is a failure of one machine in an update run, with the reason the run shows for it (plot D12).
type updateFault struct {
	reason string
	err    error
}

func (f *updateFault) Error() string { return f.err.Error() }
func (f *updateFault) Unwrap() error { return f.err }

func fault(reason string, err error) error {
	if err == nil {
		return nil
	}
	var known *updateFault
	if errors.As(err, &known) {
		return err
	}
	return &updateFault{reason: reason, err: err}
}

// sshFault reads a failed ssh step: ssh itself exits 255 when it cannot reach the machine; any other exit is the
// remote command refusing.
func sshFault(err error) error {
	var failed *outpostssh.Error
	if errors.As(err, &failed) && failed.ExitCode != 255 {
		return fault(string(protocol.UpdateFailureReasonRefused), err)
	}
	if errors.As(err, &failed) || errors.Is(err, context.DeadlineExceeded) {
		return fault(string(protocol.UpdateFailureReasonUnreachable), err)
	}
	return fault(string(protocol.UpdateFailureReasonRefused), err)
}

func reasonOf(err error) string {
	var known *updateFault
	if errors.As(err, &known) {
		return known.reason
	}
	return string(protocol.UpdateFailureReasonRefused)
}

func (d *Daemon) setUpdateRow(run store.UpdateRun, row store.UpdateRunOutpost) {
	d.logf("update run %s: %s %s %s %s", run.ID, cmp.Or(row.Role, store.UpdateRoleOutpost), row.Name, row.State, row.Detail)
	if err := d.store.SetUpdateRunOutpost(run.ID, row); err != nil {
		d.logf("update run %s: record %s: %v", run.ID, row.Name, err)
	}
	d.publishFact(FactUpdateChanged, run.ID, nil)
}

func failedRow(row store.UpdateRunOutpost, err error) store.UpdateRunOutpost {
	row.State, row.Detail, row.Reason, row.Action = store.UpdateOutpostFailed, err.Error(), reasonOf(err), actionUpdate
	return row
}

// homeBridged runs when this machine's dial reaches its home: the builds are equal, so this is the build they share.
func (d *Daemon) homeBridged() {
	status := d.enrollmentStatus()
	d.recordSharedBuild(sharedBuild{HomeID: status.HomeID, Build: d.bridgeIdentity().Build, At: time.Now()})
	defer pausepoint.At(pausepoint.HomeBridged)
	r := &d.outpost
	r.mu.Lock()
	r.refusedBy = nil
	if r.homeBridged != nil {
		close(r.homeBridged)
		r.homeBridged = nil
	}
	r.mu.Unlock()
}

func (d *Daemon) homeBridgedSignal() <-chan struct{} {
	r := &d.outpost
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.homeBridged == nil {
		r.homeBridged = make(chan struct{})
	}
	return r.homeBridged
}

// homeRefusedByBuild decides what a build refusal from the home starts. Only an app machine whose build changed
// while its home stayed on the build they shared updates the home by itself; the record goes as the update starts,
// so a failed update cannot start another. It returns the refusal as the dial shows it.
func (d *Daemon) homeRefusedByBuild(destination string, home bridge.Identity, refusal error) error {
	r := &d.outpost
	r.mu.Lock()
	r.refusedBy = &home
	r.mu.Unlock()
	self := d.bridgeIdentity().Build
	status := d.enrollmentStatus()
	record, recorded := d.readSharedBuild()
	shared := recorded && record.HomeID == status.HomeID
	d.logf("home %s refused build %s with its build %s; the build they last shared: %s", home.Name, self, home.Build, record.Build)
	updates := d.on(setting.SelfUpdateEnabled)
	switch {
	case shared && record.Build == home.Build && record.Build != self && updates:
		if _, err := d.startHomeUpdate(destination, d.homeRow(home)); err != nil {
			d.logf("update home %s: %v", home.Name, err)
		}
		return refusal
	case shared && record.Build == self:
		action := catchUpAction(home.Build)
		if updates {
			d.recordHomeDifference(home, true, action)
		}
		return &bridge.Refusal{Peer: &home, Reason: "build", Detail: fmt.Sprintf("%s runs build %s, newer than this machine's %s; update this machine: %s", home.Name, home.Build, self, cmp.Or(action, rebuildFromWorktree))}
	case updates:
		d.recordHomeDifference(home, false, "")
	}
	return refusal
}

// catchUpAction brings this machine to home's build: the release's page, the command that builds a commit, or
// none for a build from a changed worktree, which only that worktree makes again.
func catchUpAction(home bridge.Build) string {
	if buildinfo.Channel != "source" {
		return outpostbuild.ReleasePageURL(buildinfo.ReleaseSource, home.Version)
	}
	commit, ok := strings.CutPrefix(home.SourceFingerprint, "git:")
	if !ok {
		return ""
	}
	command := "git checkout " + commit + " && make install"
	if buildinfo.RepositoryPath != "" {
		command = "cd " + buildinfo.RepositoryPath + " && " + command
	}
	return command
}

func (d *Daemon) homeRow(home bridge.Identity) store.UpdateRunOutpost {
	return store.UpdateRunOutpost{ID: home.MachineID, Name: home.Name, Role: store.UpdateRoleHome, Build: home.Build.String()}
}

func (d *Daemon) appMachineRow() store.UpdateRunOutpost {
	self := d.bridgeIdentity()
	return store.UpdateRunOutpost{ID: d.store.MachineID(), Name: self.Name, Role: store.UpdateRoleAppMachine, Build: self.Build.String()}
}

// recordHomeDifference keeps one finished run that shows both builds while the home refuses this machine's, so
// Settings, the banner and attn update status show it with the home away too. Nothing installs.
func (d *Daemon) recordHomeDifference(home bridge.Identity, behind bool, command string) {
	d.updateRuns.mu.Lock()
	self := d.bridgeIdentity().Build.String()
	if latest := d.latestUpdateRun(); latest != nil && (latest.Open() || latest.InstallKind == installKindHome && latest.TargetBuild == self && runShowsHomeOn(*latest, home.Build.String()) && !d.homeRunSettled(*latest)) {
		d.updateRuns.mu.Unlock()
		return
	}
	run, err := d.createUpdateRun(installKindHome)
	d.updateRuns.mu.Unlock()
	if err != nil {
		d.logf("record the build difference with home %s: %v", home.Name, err)
		return
	}
	if err := d.store.SetUpdateRunTarget(run.ID, self); err != nil {
		d.logf("update run %s: %v", run.ID, err)
	}
	homeRow := d.homeRow(home)
	homeRow.State = store.UpdateOutpostDone
	d.setUpdateRow(run, homeRow)
	app := d.appMachineRow()
	app.State, app.Action = store.UpdateOutpostSkipped, actionUpdate
	outcome := fmt.Sprintf("Nothing installed: %s runs %s, this machine runs %s.", home.Name, home.Build, self)
	if behind {
		app.State, app.Reason, app.Action = store.UpdateOutpostFailed, string(protocol.UpdateFailureReasonBehind), command
		app.Detail = home.Name + " runs a newer build"
		if command == "" {
			app.Detail += "; " + rebuildFromWorktree
		}
	} else {
		app.Detail = home.Name + " runs another build"
	}
	d.setUpdateRow(run, app)
	d.finishUpdateRun(run, protocol.UpdatePhaseFailed, outcome)
}

// homeRunSettled says whether a finished update of the home no longer tells how the two machines stand: a restart
// of this machine cut it, or the home answered this machine after it ended.
func (d *Daemon) homeRunSettled(run store.UpdateRun) bool {
	if run.Open() {
		return false
	}
	for _, row := range run.Outposts {
		if row.Role == store.UpdateRoleHome && row.Reason == string(protocol.UpdateFailureReasonInterrupted) {
			return true
		}
	}
	shared, ok := d.readSharedBuild()
	return ok && shared.At.After(run.FinishedAt)
}

func runShowsHomeOn(run store.UpdateRun, build string) bool {
	for _, row := range run.Outposts {
		if row.Role == store.UpdateRoleHome {
			return row.Build == build
		}
	}
	return false
}

func (d *Daemon) createUpdateRun(kind string) (store.UpdateRun, error) {
	logDir := filepath.Join(d.dataRoot, "update-logs")
	if err := os.MkdirAll(logDir, 0o700); err != nil {
		return store.UpdateRun{}, fmt.Errorf("create the update log folder %s: %w", logDir, err)
	}
	id := uuid.NewString()
	run, err := d.store.CreateUpdateRun(id, kind, string(protocol.UpdatePhasePreparing), filepath.Join(logDir, id+".log"), time.Now())
	if err != nil {
		return store.UpdateRun{}, err
	}
	d.publishFact(FactUpdateChanged, run.ID, nil)
	return run, nil
}

// startManualHomeUpdate is Update on an app machine whose home refuses its build.
// startManualHomeUpdate pushes this machine's build to its home: the home that refused it, or the home of the failed
// update that offers Update, which a restart of this machine leaves as the only record of it.
func (d *Daemon) startManualHomeUpdate() (*store.UpdateRun, error) {
	if run := d.latestUpdateRun(); run != nil && run.Open() {
		return run, nil
	}
	status := d.enrollmentStatus()
	r := &d.outpost
	r.mu.Lock()
	refusedBy := r.refusedBy
	r.mu.Unlock()
	var home store.UpdateRunOutpost
	if refusedBy != nil {
		home = d.homeRow(*refusedBy)
	} else if shown := d.homeOfRunOfferingUpdate(); shown != nil {
		home = store.UpdateRunOutpost{ID: shown.ID, Name: shown.Name, Role: store.UpdateRoleHome}
		if shown.Reason != string(protocol.UpdateFailureReasonNotBack) {
			home.Build = shown.Build
		}
	} else {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "this machine is not refused by its home's build, so there is nothing to push; outposts update from the home")
	}
	return d.startHomeUpdate(status.Dial, home)
}

// homeOfRunOfferingUpdate is the home row of the finished home run that offers Update and still tells how the two
// machines stand.
func (d *Daemon) homeOfRunOfferingUpdate() *store.UpdateRunOutpost {
	run := d.latestUpdateRun()
	if run == nil || run.InstallKind != installKindHome || d.homeRunSettled(*run) {
		return nil
	}
	var home *store.UpdateRunOutpost
	offers := false
	for _, row := range run.Outposts {
		if row.Role == store.UpdateRoleHome {
			home = &row
		}
		offers = offers || (row.Role == store.UpdateRoleHome || row.Role == store.UpdateRoleAppMachine) && row.Action == actionUpdate
	}
	if !offers {
		return nil
	}
	return home
}

func (d *Daemon) startHomeUpdate(destination string, homeRow store.UpdateRunOutpost) (*store.UpdateRun, error) {
	d.updateRuns.mu.Lock()
	defer d.updateRuns.mu.Unlock()
	if run := d.latestUpdateRun(); run != nil && run.Open() {
		return run, nil
	}
	d.forgetSharedBuild()
	run, err := d.createUpdateRun(installKindHome)
	if err != nil {
		return nil, err
	}
	self := d.bridgeIdentity().Build
	run.TargetBuild = self.String()
	if err := d.store.SetUpdateRunTarget(run.ID, run.TargetBuild); err != nil {
		return nil, err
	}
	app := d.appMachineRow()
	app.State = store.UpdateOutpostDone
	d.setUpdateRow(run, app)
	homeRow.State, homeRow.Detail = store.UpdateOutpostStaging, "connecting"
	d.setUpdateRow(run, homeRow)
	d.life.Go("updateHome", func() { d.runHomeUpdate(run, destination, homeRow) })
	return d.latestUpdateRun(), nil
}

func (d *Daemon) runHomeUpdate(run store.UpdateRun, destination string, row store.UpdateRunOutpost) {
	ctx := d.life.Context()
	staging, cancel := context.WithTimeout(ctx, selfupdate.BuildTimeoutFromEnv())
	defer cancel()
	d.setUpdatePhase(run, protocol.UpdatePhaseStaging)
	pausepoint.At(pausepoint.HomeUpdateStaging)
	step := func(detail string) {
		d.logf("update run %s: home %s %s", run.ID, row.Name, detail)
		row.State, row.Detail = store.UpdateOutpostStaging, detail
		d.setUpdateRow(run, row)
	}
	home, err := d.stageHomeAndFleet(staging, destination, d.bridgeIdentity().Build, nil, step)
	if err == nil {
		pausepoint.At(pausepoint.HomeUpdateStaged)
		d.setUpdatePhase(run, protocol.UpdatePhaseApplying)
		row.State, row.Detail = store.UpdateOutpostSwitching, ""
		d.setUpdateRow(run, row)
		err = d.switchHome(ctx, home)
	}
	if err != nil {
		d.logf("update run %s: home %s failed (%s): %v", run.ID, row.Name, reasonOf(err), err)
		outcome := fmt.Sprintf("%s stays on its build: %v", row.Name, err)
		if reasonOf(err) == string(protocol.UpdateFailureReasonNotBack) {
			row.Build = run.TargetBuild
			outcome = fmt.Sprintf("%s switched to %s and did not connect again: %v", row.Name, run.TargetBuild, err)
		}
		d.setUpdateRow(run, failedRow(row, err))
		d.finishUpdateRun(run, protocol.UpdatePhaseFailed, outcome)
		return
	}
	d.logf("update run %s: home %s is back on %s", run.ID, row.Name, d.bridgeIdentity().Build)
	row.State, row.Detail, row.Build = store.UpdateOutpostDone, "", d.bridgeIdentity().Build.String()
	d.setUpdateRow(run, row)
	d.finishUpdateRun(run, protocol.UpdatePhaseDone, "attn is now running "+row.Build+" on "+row.Name+". Its outposts switch to it in the home's run.")
}

// stagedHome is a home that holds a build this machine sent it, with the home's outposts staged for that build too.
type stagedHome struct {
	remote   *outpostssh.Client
	binaries outpostbuild.Binaries
	build    bridge.Build
}

// stageHomeAndFleet stages build on the home at destination, then has the home stage it on its outposts. Nothing
// switches.
func (d *Daemon) stageHomeAndFleet(ctx context.Context, destination string, build bridge.Build, without []string, step func(string)) (stagedHome, error) {
	remote := d.homeSSH(destination)
	if err := remote.EnsureMaster(ctx); err != nil {
		return stagedHome{}, fault(string(protocol.UpdateFailureReasonUnreachable), err)
	}
	probe, err := remote.Probe(ctx)
	if err != nil {
		return stagedHome{}, sshFault(err)
	}
	status := d.enrollmentStatus()
	if !probe.Enrollment.IsHome() || probe.Enrollment.HomeID != status.HomeID {
		return stagedHome{}, fault(string(protocol.UpdateFailureReasonRefused), fmt.Errorf("%s is not the home of this machine (%s); it reports %s", destination, status.HomeID, probe.Enrollment.Describe()))
	}
	binaries, err := d.outpostBinaries(ctx, build, probe.Platform, step)
	if err != nil {
		return stagedHome{}, fault(string(protocol.UpdateFailureReasonNoBuild), err)
	}
	if err := remote.Stage(ctx, binaries, build, step); err != nil {
		return stagedHome{}, sshFault(err)
	}
	step("staging its outposts")
	if err := d.stageFleetAtHome(ctx, remote, build, without, step); err != nil {
		return stagedHome{}, err
	}
	return stagedHome{remote: remote, binaries: binaries, build: build}, nil
}

// stageFleetAtHome has the home stage build on its outposts. The home never connects to this machine, so it answers
// each outpost platform its build cache lacks, and this machine sends that platform and asks again. A home whose attn
// predates stage-fleet stages nothing, and its outposts take Update outposts at the home once it switched.
func (d *Daemon) stageFleetAtHome(ctx context.Context, remote *outpostssh.Client, build bridge.Build, without []string, step func(string)) error {
	from := outpostssh.Pusher{MachineID: d.store.MachineID(), Name: d.bridgeIdentity().Name}
	var sent []string
	for {
		answer, err := remote.StageFleet(ctx, build, from, without)
		var refused *outpostssh.Error
		if errors.As(err, &refused) && refused.ExitCode == outpostssh.UnknownCommandExit {
			d.logf("update to %s: the home's attn predates stage-fleet, so its outposts stay on their build until Update outposts at the home", build)
			return nil
		}
		if err != nil {
			return sshFault(err)
		}
		var result protocol.StageFleetResult
		if err := json.Unmarshal(answer, &result); err != nil {
			return fault(string(protocol.UpdateFailureReasonRefused), fmt.Errorf("the home answered the request to stage its outposts with %q: %w", answer, err))
		}
		if len(result.MissingPlatforms) == 0 {
			return nil
		}
		for _, platform := range result.MissingPlatforms {
			if slices.Contains(sent, platform) {
				return fault(string(protocol.UpdateFailureReasonRefused), fmt.Errorf("the home still lacks the %s binaries this machine sent it", platform))
			}
			step("sending its outposts' " + platform + " binaries")
			binaries, err := d.outpostBinaries(ctx, build, platform, step)
			if err != nil {
				return fault(string(protocol.UpdateFailureReasonNoBuild), err)
			}
			if err := remote.PutCache(ctx, binaries, build, platform); err != nil {
				return sshFault(err)
			}
			sent = append(sent, platform)
		}
	}
}

// switchHomeBinaries makes the staged build the home's installed one. The home's daemon keeps running until this
// machine's next dial runs the new attn, which restarts it.
func (d *Daemon) switchHomeBinaries(ctx context.Context, home stagedHome) error {
	if err := home.remote.Switch(ctx, home.binaries, home.build, true, &outpostssh.Pusher{MachineID: d.store.MachineID(), Name: d.bridgeIdentity().Name}); err != nil {
		return sshFault(err)
	}
	pausepoint.At(pausepoint.HomeUpdateSwitched)
	return nil
}

// switchHome switches the home to this machine's build and redials it. The home restarts on the new build when the
// dial runs the new attn, and its terminals live on in the shared PTY host.
func (d *Daemon) switchHome(ctx context.Context, home stagedHome) error {
	if conn := d.homeBridge(); conn != nil && conn.Peer().Build == d.bridgeIdentity().Build {
		return nil
	}
	if err := d.switchHomeBinaries(ctx, home); err != nil {
		return err
	}
	d.kickHomeDial()
	return d.awaitHomeOnThisBuild(ctx)
}

func (d *Daemon) kickHomeDial() {
	r := &d.outpost
	r.mu.Lock()
	dial := r.dial
	r.mu.Unlock()
	if dial != nil {
		dial.kick()
	}
}

func (d *Daemon) awaitHomeOnThisBuild(ctx context.Context) error {
	self := d.bridgeIdentity().Build
	bridged := d.homeBridgedSignal()
	if conn := d.homeBridge(); conn != nil && conn.Peer().Build == self {
		return nil
	}
	wait := stepclock.NewTimer(HomeRejoinTimer, rejoinOnNewBuild)
	defer wait.Stop()
	select {
	case <-bridged:
		return nil
	case <-ctx.Done():
		return ctx.Err()
	case <-wait.C():
		return fault(string(protocol.UpdateFailureReasonNotBack), fmt.Errorf("switched to %s and did not connect on it within %s", self, rejoinOnNewBuild))
	}
}

// stageHomeForRun stages run's build on this machine's home and its outposts before this machine installs it. A home
// that cannot be reached is skipped: this machine installs alone and updates the home when the home refuses its build.
func (d *Daemon) stageHomeForRun(ctx context.Context, run store.UpdateRun, build bridge.Build, without []string) (*stagedHome, store.UpdateRunOutpost, error) {
	row := d.knownHomeRow()
	if row.Build == build.String() {
		row.State, row.Detail = store.UpdateOutpostDone, "already runs this build"
		d.setUpdateRow(run, row)
		return nil, row, nil
	}
	step := func(detail string) {
		row.State, row.Detail = store.UpdateOutpostStaging, detail
		d.setUpdateRow(run, row)
	}
	step("connecting")
	home, err := d.stageHomeAndFleet(ctx, d.enrollmentStatus().Dial, build, without, step)
	switch {
	case err != nil && reasonOf(err) == string(protocol.UpdateFailureReasonUnreachable):
		row.State, row.Reason, row.Action = store.UpdateOutpostSkipped, reasonOf(err), ""
		row.Detail = "Unreachable: " + err.Error() + "; this machine updates it once it answers"
		d.setUpdateRow(run, row)
		return nil, row, nil
	case err != nil:
		d.setUpdateRow(run, failedRow(row, err))
		return nil, row, err
	}
	row.State, row.Detail = store.UpdateOutpostStaged, ""
	d.setUpdateRow(run, row)
	return &home, row, nil
}

func (d *Daemon) knownHomeRow() store.UpdateRunOutpost {
	if conn := d.homeBridge(); conn != nil {
		return d.homeRow(conn.Peer())
	}
	r := &d.outpost
	r.mu.Lock()
	refusedBy := r.refusedBy
	r.mu.Unlock()
	if refusedBy != nil {
		return d.homeRow(*refusedBy)
	}
	status := d.enrollmentStatus()
	return store.UpdateRunOutpost{ID: status.HomeID, Name: status.Dial, Role: store.UpdateRoleHome}
}

func (d *Daemon) dialsHome() bool {
	status := d.enrollmentStatus()
	return status.IsOutpost() && status.Dial != ""
}

// answerUpdateStatusAwayFromHome answers attn update status on an app machine whose bridge to its home is down,
// from this machine's own run: the home cannot answer, and this machine's run holds its row and the home's. The
// fleet is the one the home last answered, so make still builds for it.
func (d *Daemon) answerUpdateStatusAwayFromHome(_ context.Context, conn net.Conn) bool {
	state, _, _ := d.outpostSettings()
	if d.enrollmentStatus().Dial == "" || state == "bridged" {
		return false
	}
	heard, ok := d.readHeardFleet()
	d.answerUpdateStatus(conn, func(status *protocol.UpdateStatus) {
		if ok {
			status.Kind, status.HomeKind, status.Outpost, status.FleetPlatforms = string(selfupdate.Outpost), protocol.Ptr(heard.HomeKind), protocol.Ptr(heard.Outpost), heard.Platforms
		}
	})
	return true
}

// answerOwnUpdateRun answers attn update status that follows a run of this machine that dials its home: the home
// holds only its own runs.
func (d *Daemon) answerOwnUpdateRun(ctx context.Context, conn net.Conn, msg *protocol.UpdateStatusMessage) bool {
	run := d.latestUpdateRun()
	if msg.RunID == nil || run == nil || run.ID != *msg.RunID {
		return false
	}
	d.handleUpdateStatus(ctx, conn)
	return true
}

// heardFleet is what this app machine's home last answered about its fleet, for make while the home is away.
type heardFleet struct {
	HomeKind  string   `json:"home_kind"`
	Outpost   string   `json:"outpost"`
	Platforms []string `json:"platforms"`
}

func (d *Daemon) heardFleetPath() string { return filepath.Join(d.dataRoot, "home-fleet.json") }

func (d *Daemon) readHeardFleet() (heardFleet, bool) {
	data, err := os.ReadFile(d.heardFleetPath())
	if err != nil {
		return heardFleet{}, false
	}
	var heard heardFleet
	return heard, json.Unmarshal(data, &heard) == nil && len(heard.Platforms) > 0
}

// recordHeardFleet keeps the fleet from the home's answer to attn update status.
func (d *Daemon) recordHeardFleet(answer []byte) {
	var response protocol.Response
	if json.Unmarshal(answer, &response) != nil || response.UpdateStatus == nil || len(response.UpdateStatus.FleetPlatforms) == 0 {
		return
	}
	status := response.UpdateStatus
	heard := heardFleet{HomeKind: protocol.Deref(status.HomeKind), Outpost: protocol.Deref(status.Outpost), Platforms: status.FleetPlatforms}
	data, err := json.Marshal(heard)
	if err != nil {
		return
	}
	if current, err := os.ReadFile(d.heardFleetPath()); err == nil && bytes.Equal(current, data) {
		return
	}
	err = os.WriteFile(d.heardFleetPath()+".tmp", data, 0o600)
	if err == nil {
		err = os.Rename(d.heardFleetPath()+".tmp", d.heardFleetPath())
	}
	if err != nil {
		d.logf("record the fleet the home answered: %v", err)
	}
}

// handleStageFleet answers attn update stage-fleet, which an app machine runs at this home over ssh.
func (d *Daemon) handleStageFleet(conn net.Conn, msg *protocol.StageFleetMessage) {
	result, err := d.stageFleet(*msg)
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, StageFleetResult: &result})
}

// stageFleet runs at the home for the app machine that pushes build to it: the outposts stage build while this home
// runs its own, and reconcileUpdateRun switches them once the app machine's dial restarts this home on build.
func (d *Daemon) stageFleet(msg protocol.StageFleetMessage) (protocol.StageFleetResult, error) {
	var target bridge.Build
	if err := json.Unmarshal([]byte(msg.Build), &target); err != nil {
		return protocol.StageFleetResult{}, fmt.Errorf("build: %w", err)
	}
	if target == d.bridgeIdentity().Build {
		return protocol.StageFleetResult{}, nil
	}
	if missing := d.missingOutpostPlatforms(target); len(missing) > 0 {
		return protocol.StageFleetResult{MissingPlatforms: missing}, nil
	}
	if latest := d.latestUpdateRun(); latest != nil && latest.Open() {
		switch {
		case latest.InstallKind != installKindFleet:
			return protocol.StageFleetResult{}, fmt.Errorf("an update of this home is under way (run %s)", latest.ID)
		case latest.TargetBuild != target.String():
			d.finishUpdateRun(*latest, protocol.UpdatePhaseFailed, fmt.Sprintf("%s pushed build %s before this home switched to %s", msg.FromName, target, latest.TargetBuild))
		case latest.Phase == string(protocol.UpdatePhaseApplying):
			return protocol.StageFleetResult{Run: updateRunToProtocol(latest)}, nil
		default:
			return protocol.StageFleetResult{}, fmt.Errorf("the outposts are still staging for %s in run %s", msg.FromName, latest.ID)
		}
	}
	d.updateRuns.mu.Lock()
	run, err := d.createUpdateRun(installKindFleet)
	if err == nil {
		run.TargetBuild = target.String()
		err = d.store.SetUpdateRunTarget(run.ID, run.TargetBuild)
	}
	d.updateRuns.mu.Unlock()
	if err != nil {
		return protocol.StageFleetResult{}, err
	}
	self := d.bridgeIdentity()
	d.setUpdateRow(run, store.UpdateRunOutpost{ID: d.store.MachineID(), Name: self.Name, Role: store.UpdateRoleHome, State: store.UpdateOutpostStaged, Build: self.Build.String(), Detail: "staged by " + msg.FromName + "; it restarts on the build at that machine's next dial"})
	d.setUpdateRow(run, store.UpdateRunOutpost{ID: msg.FromMachine, Name: msg.FromName, Role: store.UpdateRoleAppMachine, State: store.UpdateOutpostStaged})
	d.setUpdatePhase(run, protocol.UpdatePhaseStaging)
	staging, cancel := context.WithTimeout(d.life.Context(), selfupdate.BuildTimeoutFromEnv())
	defer cancel()
	if failed := d.stageOutposts(staging, run, target, msg.WithoutOutposts, msg.FromMachine); len(failed) > 0 {
		cause := "could not stage " + strings.Join(failed, "; ") + ". Nothing switched"
		d.failUpdateRun(run, cause)
		return protocol.StageFleetResult{}, errors.New(cause)
	}
	d.setUpdatePhase(run, protocol.UpdatePhaseApplying)
	return protocol.StageFleetResult{Run: updateRunToProtocol(d.latestUpdateRun())}, nil
}

// supplyOutpostBuild runs on the app machine that holds its build's source: it sends the build's binaries for an
// outpost platform into its home's cache.
func (d *Daemon) supplyOutpostBuild(ctx context.Context, msg protocol.SupplyOutpostBuildMessage) (struct{}, error) {
	status := d.enrollmentStatus()
	if !status.IsOutpost() || status.Dial == "" {
		return struct{}{}, errors.New("this machine does not dial its home, so it cannot send builds to it")
	}
	self := d.bridgeIdentity().Build
	binaries, err := d.outpostBinaries(ctx, self, msg.Platform, func(string) {})
	if err != nil {
		return struct{}{}, err
	}
	return struct{}{}, d.homeSSH(status.Dial).PutCache(ctx, binaries, self, msg.Platform)
}

// sourceBinaries asks the machine holding the source of this home's build for an outpost platform's binaries.
func (d *Daemon) sourceBinaries(ctx context.Context, cache string, source outpostbuild.Source, platform string, phase func(string)) (outpostbuild.Binaries, error) {
	phase("building")
	if _, err := Call[struct{}](ctx, d.router(), protocol.SupplyOutpostBuildMessage{Cmd: protocol.CmdSupplyOutpostBuild, Host: source.MachineID, Platform: platform}); err != nil {
		return outpostbuild.Binaries{}, fault(string(protocol.UpdateFailureReasonNoBuild), fmt.Errorf("%s holds the source of this build and could not send its %s binaries: %v", source.Name, platform, err))
	}
	cached, ok := outpostbuild.Cached(cache, source.Build, platform)
	if !ok {
		return outpostbuild.Binaries{}, fault(string(protocol.UpdateFailureReasonNoBuild), fmt.Errorf("%s sent an incomplete %s build", source.Name, platform))
	}
	return cached, nil
}
