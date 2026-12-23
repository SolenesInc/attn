package daemon

import (
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/protocol"
)

type taskChangedPayload struct {
	Profiles     []string `json:"profiles,omitempty"`
	ProfileOwned bool     `json:"profile_owned,omitempty"`
}

func isProfileOwnedJob(job *jobs.Job) bool {
	if job == nil {
		return false
	}
	switch job.Kind {
	case sessionActivityKind, sessionTitleKind, sessionPullRequestSettleKind:
		return true
	case conversationKeepKind:
		return job.UniqueKey != "" && job.UniqueKey != "all"
	default:
		return false
	}
}

func (d *Daemon) pullRequestWatchProfiles(prID string) []string {
	if d.store == nil || strings.TrimSpace(prID) == "" {
		return nil
	}
	var owners []string
	for _, watch := range d.store.PullRequestWatches() {
		if watch.PRID != prID {
			continue
		}
		profileID, err := d.pullRequestWatchProfileID(watch)
		if err != nil || profileID == "" || slices.Contains(owners, profileID) {
			continue
		}
		owners = append(owners, profileID)
	}
	return owners
}

func (d *Daemon) jobTargetProfiles(job *jobs.Job) []string {
	if job == nil {
		return nil
	}
	switch job.Kind {
	case sessionActivityKind, sessionTitleKind:
		subject := protocol.SessionID(strings.TrimSpace(jobSubject(job)))
		if owner := d.sessionProfileOwner(subject); owner != "" {
			return []string{owner}
		}
		if owner := d.monitorProfileOwner(job, subject); owner != "" {
			return []string{owner}
		}
	case sessionPullRequestSettleKind:
		return d.pullRequestWatchProfiles(job.UniqueKey)
	case conversationKeepKind:
		if job.UniqueKey != "" && job.UniqueKey != "all" {
			return []string{job.UniqueKey}
		}
	}
	return nil
}

func (d *Daemon) monitorProfileOwner(job *jobs.Job, subject protocol.SessionID) string {
	if job == nil {
		return ""
	}
	for _, candidate := range d.monitors().registry.Monitors() {
		matches := subject != "" && candidate.Session() == subject
		if !matches && job.Kind == sessionTitleKind {
			matches = candidate.TitleKey() == job.UniqueKey || candidate.Session() == protocol.SessionID(job.UniqueKey)
		}
		if !matches {
			continue
		}
		if session, _ := candidate.TitleTarget(); session != nil && session.ProfileID != "" {
			return session.ProfileID
		}
	}
	return ""
}

func (d *Daemon) jobVisibleToProfile(job *jobs.Job, profileID string) bool {
	if job == nil || profileID == "" {
		return true
	}
	owners := d.jobTargetProfiles(job)
	if len(owners) > 0 {
		return slices.Contains(owners, profileID)
	}
	return !isProfileOwnedJob(job)
}

func taskToProtocol(t *jobs.Job) protocol.Task {
	pt := protocol.Task{
		ID:            t.ID,
		Kind:          t.Kind,
		Subject:       jobSubject(t),
		State:         string(t.State),
		Attempts:      t.Attempts,
		NextAttemptAt: t.ScheduledAt.UTC().Format(time.RFC3339),
		CreatedAt:     t.CreatedAt.UTC().Format(time.RFC3339),
		UpdatedAt:     t.UpdatedAt.UTC().Format(time.RFC3339),
	}
	if t.LastError != "" {
		pt.LastError = protocol.Ptr(t.LastError)
	}
	if t.LastDiagnostic != "" {
		pt.LastDiagnostic = protocol.Ptr(t.LastDiagnostic)
	}
	return pt
}

func tasksToProtocol(ts []*jobs.Job) []protocol.Task {
	out := make([]protocol.Task, 0, len(ts))
	for _, t := range ts {
		if t == nil {
			continue
		}
		out = append(out, taskToProtocol(t))
	}
	return out
}

func (d *Daemon) registerTaskCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdTaskList, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.TaskListMessage) {
		d.sendTaskListWSResult(client, protocol.Deref(msg.RequestID))
	})
	onApp(commands, protocol.CmdTaskRetry, besideClient, servedInRecovery, func(client *wsClient, msg *protocol.TaskRetryMessage) {
		d.sendTaskRetryWSResult(client, protocol.Deref(msg.RequestID), msg.TaskID)
	})
}

func (d *Daemon) sendTaskListWSResult(client *wsClient, requestID string) {
	runner := d.jobQueueRef()
	if runner == nil {
		d.sendToClient(client, protocol.TaskListResultMessage{
			Event:     protocol.EventTaskListResult,
			RequestID: requestID,
			Success:   true,
		})
		return
	}
	list, err := runner.List()
	selected := client.selectedProfile()
	if err == nil && selected != "" && !client.machineLink && !d.enrollmentStatus().IsOutpost() {
		filtered := make([]*jobs.Job, 0, len(list))
		for _, job := range list {
			if d.jobVisibleToProfile(job, selected) {
				filtered = append(filtered, job)
			}
		}
		list = filtered
	}
	msg := protocol.TaskListResultMessage{
		Event:     protocol.EventTaskListResult,
		RequestID: requestID,
		Success:   err == nil,
		Tasks:     tasksToProtocol(list),
	}
	if err != nil {
		msg.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, msg)
}

func (d *Daemon) sendTaskRetryWSResult(client *wsClient, requestID, taskID string) {
	runner := d.jobQueueRef()
	if runner == nil {
		d.sendToClient(client, protocol.TaskRetryResultMessage{
			Event:     protocol.EventTaskRetryResult,
			RequestID: requestID,
			Success:   false,
			Error:     protocol.Ptr("task runner unavailable"),
		})
		return
	}
	task, err := runner.Retry(taskID)
	msg := protocol.TaskRetryResultMessage{
		Event:     protocol.EventTaskRetryResult,
		RequestID: requestID,
		Success:   err == nil,
	}
	if err != nil {
		msg.Error = protocol.Ptr(err.Error())
	} else if task != nil {
		pt := taskToProtocol(task)
		msg.Task = &pt
	}
	d.sendToClient(client, msg)
}

func (d *Daemon) projectTasksChanged(ev bus.Event) {
	if d.enrollmentStatus().IsOutpost() {
		d.projectSnapshot(snapshotTasks, func() {
			d.wsHub.PublishPerProfile(func(string) (any, bool) {
				return protocol.TasksChangedMessage{
					Event: protocol.EventTasksChanged,
				}, true
			})
		})
		return
	}
	var payload taskChangedPayload
	if len(ev.Payload) > 0 {
		_ = ev.Decode(&payload)
	}
	profiles := payload.Profiles
	profileOwned := payload.ProfileOwned
	if len(profiles) == 0 && ev.Subject != "" {
		if runner := d.jobQueueRef(); runner != nil {
			if job, err := runner.Get(ev.Subject); err == nil && job != nil {
				profiles = d.jobTargetProfiles(job)
				profileOwned = profileOwned || isProfileOwnedJob(job)
			}
		}
	}
	if len(profiles) > 0 {
		for _, profileID := range profiles {
			pid := profileID
			d.projectSnapshot(snapshotTasks+":"+pid, func() {
				d.wsHub.PublishToProfile(pid, protocol.TasksChangedMessage{
					Event: protocol.EventTasksChanged,
				})
			})
		}
		return
	}
	if profileOwned {
		return
	}
	d.projectSnapshot(snapshotTasks, func() {
		d.wsHub.PublishPerProfile(func(string) (any, bool) {
			return protocol.TasksChangedMessage{
				Event: protocol.EventTasksChanged,
			}, true
		})
	})
}
