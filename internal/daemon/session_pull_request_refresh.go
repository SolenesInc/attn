package daemon

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/github"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/prreadiness"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

const (
	sessionPullRequestRefreshKind    = "session_pull_request_refresh"
	sessionPullRequestSettleKind     = "session_pull_request_settle"
	sessionPullRequestRefreshTimeout = 2 * time.Minute
)

const sessionPullRequestRefreshTick = protocol.HeatHotInterval

const (
	sessionPullRequestOpen   = "open"
	sessionPullRequestMerged = "merged"
	sessionPullRequestClosed = "closed"
)

type sessionPRHost interface {
	FetchPullRequestSnapshot(repo string, number int) (*github.PullRequestSnapshot, error)
	FetchPullRequestReviewStatus(repo string, number int) (string, error)
	IsRateLimited(resource string) (bool, time.Time)
	GetRateLimit(resource string) *github.RateLimitInfo
}

type sessionPRReadinessHost interface {
	FetchPullRequestReadiness(context.Context, string, int) (*prreadiness.Observation, error)
	FetchPullRequestFeedback(context.Context, string, int) ([]prreadiness.FeedbackItem, []prreadiness.ThreadState, error)
}

func (d *Daemon) sessionPRHostFor(host string) (sessionPRHost, bool) {
	if d.home.sessionPRHosts != nil {
		return d.home.sessionPRHosts(host)
	}
	if d.ghRegistry == nil {
		return nil, false
	}
	client, ok := d.ghRegistry.Get(host)
	if !ok {
		return nil, false
	}
	return client, true
}

func (d *Daemon) registerSessionPullRequestRefreshCron(runner *jobs.Runner) {
	if err := runner.RegisterWith(
		sessionPullRequestSettleKind,
		d.sessionPullRequestSettleHandler,
		jobs.HandlerConfig{Timeout: sessionPullRequestRefreshTimeout},
	); err != nil {
		d.logf("session pull requests: register settle deadline: %v", err)
	}
	if err := runner.RegisterCron(
		sessionPullRequestRefreshKind,
		sessionPullRequestRefreshTick,
		d.sessionPullRequestRefreshHandler,
		jobs.HandlerConfig{Timeout: sessionPullRequestRefreshTimeout},
	); err != nil {
		d.logf("session pull requests: register refresh tick: %v", err)
	}
}

func (d *Daemon) sessionPullRequestRefreshHandler(ctx context.Context, _ *jobs.Job) (any, error) {
	fetched, changed := d.refreshSessionPullRequestsContext(ctx, d.clock.Now(), "")
	return map[string]any{"fetched": fetched, "changed": changed}, context.Cause(ctx)
}

type sessionPullRequestSettlePayload struct {
	PRID string `json:"pr_id"`
}

func (d *Daemon) sessionPullRequestSettleHandler(ctx context.Context, job *jobs.Job) (any, error) {
	var payload sessionPullRequestSettlePayload
	if err := job.DecodePayload(&payload); err != nil {
		return nil, err
	}
	fetched, changed := d.refreshSessionPullRequestsContext(ctx, d.clock.Now(), payload.PRID)
	return map[string]any{"fetched": fetched, "changed": changed}, context.Cause(ctx)
}

type sessionPullRequestGroup struct {
	prID     string
	host     string
	repo     string
	number   int
	previous store.SessionPullRequestStatus
	sessions []string
	watches  []store.PullRequestWatch
	due      bool
}

func (d *Daemon) refreshSessionPullRequestsContext(ctx context.Context, now time.Time, forcePRID string) (fetched, changed int) {
	d.home.sessionPRRefreshMu.Lock()
	defer d.home.sessionPRRefreshMu.Unlock()
	if d.store == nil {
		return 0, 0
	}
	records := d.store.OpenSessionPullRequests()
	watches := d.store.PullRequestWatches()
	watchedRecords := d.store.WatchedSessionPullRequests()
	records = sessionPullRequestRecordsForWatches(records, watchedRecords, watches)
	if len(records) == 0 {
		return 0, 0
	}
	if d.hasInactiveSessionPullRequest(records) {
		schema, err := d.seedsCollection()
		if err == nil {
			var refreshable []store.SessionPullRequestRecord
			refreshable, err = d.store.OpenSessionPullRequestsReferencedBy(*schema, garden.HarvestWhenPullRequestField)
			if err == nil {
				records = refreshable
			}
		}
		if err != nil {
			if !docstore.IsUndeclaredCollection(err) {
				d.logf("session pull requests: selecting armed rows: %v", err)
			}
			records = d.activeSessionPullRequests(records)
		}
	}
	records = sessionPullRequestRecordsForWatches(records, watchedRecords, watches)
	groups := d.dueSessionPullRequests(records, watches, now, forcePRID)
	if len(groups) == 0 {
		return 0, 0
	}

	limitedRequests := make(map[string]time.Time)
	limitedResources := make(map[string]time.Time)
	var changedSessions []string
	for _, group := range groups {
		if ctx.Err() != nil {
			break
		}
		resource := "core"
		if len(group.watches) > 0 {
			resource = "graphql"
		}
		limitKey := group.host + "\x00" + resource
		if _, limited := limitedRequests[limitKey]; limited {
			continue
		}
		host, ok := d.sessionPRHostFor(group.host)
		if !ok {
			d.logf("session pull requests: no GitHub client for host %s, %s stays as recorded", group.host, group.prID)
			changedSessions = append(changedSessions, d.recordPullRequestWatchFailures(group, fmt.Errorf("GitHub monitoring is unavailable for host %s", group.host), now)...)
			d.markSessionPullRequestChecked(group.prID, now)
			continue
		}
		if limited, resetAt := host.IsRateLimited(resource); limited {
			d.logf("session pull requests: %s rate limited until %s", group.host, resetAt.Format(time.RFC3339))
			limitedRequests[limitKey] = resetAt
			recordSessionPullRequestLimit(limitedResources, resource, resetAt)
			changedSessions = append(changedSessions, d.recordPullRequestWatchFailures(group, fmt.Errorf("GitHub %s rate limited until %s", resource, resetAt.Format(time.RFC3339)), now)...)
			continue
		}

		status, observation, feedbackErr, err := d.fetchSessionPullRequestStatus(ctx, host, group)
		if err != nil {
			if errors.Is(err, github.ErrStopping) {
				break
			}
			gone := d.notFoundForAColdInterval(group.prID, err, now)
			if resetAt, limited := hostRateLimitReset(host, resource, err); limited {
				d.logf("session pull requests: %s rate limited mid-refresh, stopping there: %v", group.host, err)
				limitedRequests[limitKey] = resetAt
				recordSessionPullRequestLimit(limitedResources, resource, resetAt)
				changedSessions = append(changedSessions, d.recordPullRequestWatchFailures(group, err, now)...)
				continue
			}
			if !gone {
				d.logf("session pull requests: refresh %s: %v", group.prID, err)
				changedSessions = append(changedSessions, d.recordPullRequestWatchFailures(group, err, now)...)
				d.markSessionPullRequestChecked(group.prID, now)
				continue
			}
			d.logf("session pull requests: GitHub has not found %s for %s, so its watches end and it is recorded closed: %v", group.prID, protocol.HeatColdInterval, err)
			delete(d.home.sessionPRNotFoundSince, group.prID)
			delete(d.home.sessionPRFailingSince, group.prID)
			status = group.previous
			status.State = sessionPullRequestClosed
			changedSessions = append(changedSessions, d.endPullRequestWatches(group, status, err, now)...)
			if err := d.store.UpdateSessionPullRequestStatus(group.prID, status, now); err != nil {
				d.logf("session pull requests: store status for %s: %v", group.prID, err)
				continue
			}
		} else {
			delete(d.home.sessionPRNotFoundSince, group.prID)
			delete(d.home.sessionPRFailingSince, group.prID)
			fetched++
			if observation != nil {
				changedSessions = append(changedSessions, d.processPullRequestWatches(group, *observation, feedbackErr, status, now)...)
				if err := d.store.UpdateUnwatchedSessionPullRequestStatus(group.prID, status, now); err != nil {
					d.logf("session pull requests: store unwatched status for %s: %v", group.prID, err)
					continue
				}
			} else if err := d.store.UpdateSessionPullRequestStatus(group.prID, status, now); err != nil {
				d.logf("session pull requests: store status for %s: %v", group.prID, err)
				continue
			}
		}
		if status == group.previous {
			continue
		}
		if status.State == sessionPullRequestMerged {
			crashpoint.At(crashAfterMergePersisted)
		}
		changed++
		if err := d.store.TouchSessionPullRequestActivity(group.prID, now); err != nil {
			d.logf("session pull requests: mark %s active: %v", group.prID, err)
		}
		changedSessions = append(changedSessions, group.sessions...)
	}

	d.broadcastSessionPullRequestLimits(limitedResources)
	if len(changedSessions) > 0 {
		published := make(map[string]bool, len(changedSessions))
		facts := make([]bus.Event, 0, len(changedSessions))
		for _, sessionID := range changedSessions {
			if published[sessionID] {
				continue
			}
			published[sessionID] = true
			facts = append(facts, bus.Event{Name: FactSessionPullRequestChanged, Subject: sessionID})
		}
		d.publishFacts(facts)
	}
	if changed > 0 {
		d.settleHarvestConditions()
	}
	return fetched, changed
}

func (d *Daemon) notFoundForAColdInterval(prID string, err error, now time.Time) bool {
	if !errors.Is(err, github.ErrNotFound) {
		delete(d.home.sessionPRNotFoundSince, prID)
		return false
	}
	since, seen := d.home.sessionPRNotFoundSince[prID]
	if !seen {
		if d.home.sessionPRNotFoundSince == nil {
			d.home.sessionPRNotFoundSince = make(map[string]time.Time)
		}
		d.home.sessionPRNotFoundSince[prID] = now
		return false
	}
	return now.Sub(since) >= protocol.HeatColdInterval
}

func (d *Daemon) dueSessionPullRequests(
	records []store.SessionPullRequestRecord, watches []store.PullRequestWatch, now time.Time, forcePRID string,
) []*sessionPullRequestGroup {
	var groups []*sessionPullRequestGroup
	byPR := make(map[string]*sessionPullRequestGroup)
	watchesByPR := make(map[string][]store.PullRequestWatch)
	for _, watch := range watches {
		watchesByPR[watch.PRID] = append(watchesByPR[watch.PRID], watch)
	}
	for _, rec := range records {
		active := d.sessionPullRequestSessionActive(rec.SessionID)
		group := byPR[rec.PRID]
		if group == nil {
			host, repo, ok := splitPullRequestRepository(rec.Repository)
			if !ok {
				d.logf("session pull requests: %s has no usable repository %q", rec.PRID, rec.Repository)
				continue
			}
			group = &sessionPullRequestGroup{
				prID: rec.PRID, host: host, repo: repo, number: rec.Number,
				previous: sessionPullRequestStatusOf(rec),
				watches:  watchesByPR[rec.PRID],
			}
			byPR[rec.PRID] = group
			groups = append(groups, group)
		}
		if active {
			group.sessions = append(group.sessions, string(rec.SessionID))
		}
		group.due = group.due || rec.PRID == forcePRID || sessionPullRequestDueForWatch(rec, len(group.watches) > 0, now)
	}

	var due []*sessionPullRequestGroup
	for _, group := range groups {
		if group.due {
			due = append(due, group)
		}
	}
	return due
}

func (d *Daemon) hasInactiveSessionPullRequest(records []store.SessionPullRequestRecord) bool {
	for _, rec := range records {
		if !d.sessionPullRequestSessionActive(rec.SessionID) {
			return true
		}
	}
	return false
}

func (d *Daemon) activeSessionPullRequests(records []store.SessionPullRequestRecord) []store.SessionPullRequestRecord {
	active := records[:0]
	for _, rec := range records {
		if d.sessionPullRequestSessionActive(rec.SessionID) {
			active = append(active, rec)
		}
	}
	return active
}

func (d *Daemon) sessionPullRequestSessionActive(sessionID protocol.SessionID) bool {
	session := d.store.Get(sessionID)
	return session != nil && session.State != protocol.SessionStateRecoverable
}

func (d *Daemon) fetchSessionPullRequestStatus(ctx context.Context, host sessionPRHost, group *sessionPullRequestGroup) (store.SessionPullRequestStatus, *prreadiness.Observation, error, error) {
	if len(group.watches) > 0 {
		readinessHost, ok := host.(sessionPRReadinessHost)
		if !ok {
			return store.SessionPullRequestStatus{}, nil, nil, errors.New("GitHub host does not support pull request readiness")
		}
		observation, err := readinessHost.FetchPullRequestReadiness(ctx, group.repo, group.number)
		if err != nil {
			return store.SessionPullRequestStatus{}, nil, nil, err
		}
		feedback, threads, feedbackErr := readinessHost.FetchPullRequestFeedback(ctx, group.repo, group.number)
		if errors.Is(feedbackErr, github.ErrStopping) {
			return store.SessionPullRequestStatus{}, nil, nil, feedbackErr
		}
		if feedbackErr == nil {
			observation.Feedback = feedback
			observation.Threads = threads
			observation.FeedbackComplete = true
		}
		status := group.previous
		status.Title = observation.Title
		status.Draft = observation.Draft
		status.State = sessionPullRequestStateFromObservation(observation)
		status.HeadSHA = observation.HeadSHA
		status.HeadBranch = observation.HeadRef
		status.MergeableState = strings.ToLower(strings.TrimSpace(observation.MergeStateStatus))
		status.CIStatus = sessionPullRequestCIStatus(observation.Checks)
		status.ReviewStatus = sessionPullRequestReviewStatus(observation.ReviewDecision)
		return status, observation, feedbackErr, nil
	}
	snapshot, err := host.FetchPullRequestSnapshot(group.repo, group.number)
	if err != nil {
		return store.SessionPullRequestStatus{}, nil, nil, err
	}

	status := group.previous
	status.Title = snapshot.Title
	status.Draft = snapshot.Draft
	status.State = sessionPullRequestStateFromSnapshot(snapshot)
	status.HeadSHA = snapshot.HeadSHA
	status.HeadBranch = snapshot.HeadRef
	if status.State != sessionPullRequestOpen {
		return status, nil, nil, nil
	}

	status.MergeableState = snapshot.MergeableState
	status.CIStatus = github.CIStatusFromMergeableState(snapshot.MergeableState)
	review, err := host.FetchPullRequestReviewStatus(group.repo, group.number)
	if err != nil {
		d.logf("session pull requests: reviews for %s: %v", group.prID, err)
		return status, nil, nil, nil
	}
	status.ReviewStatus = review
	return status, nil, nil, nil
}

func sessionPullRequestCIStatus(checks []prreadiness.Check) string {
	if len(checks) == 0 {
		return "none"
	}
	result := "success"
	for _, check := range checks {
		switch strings.ToLower(check.State) {
		case "failure", "failed":
			return "failure"
		case "pending":
			result = "pending"
		}
	}
	return result
}

func sessionPullRequestReviewStatus(decision string) string {
	switch strings.ToUpper(strings.TrimSpace(decision)) {
	case "APPROVED":
		return "approved"
	case "CHANGES_REQUESTED":
		return "changes_requested"
	case "REVIEW_REQUIRED":
		return "pending"
	case "":
		return "none"
	default:
		return "unavailable"
	}
}

func sessionPullRequestStateFromObservation(observation *prreadiness.Observation) string {
	if strings.EqualFold(observation.State, sessionPullRequestOpen) {
		return sessionPullRequestOpen
	}
	if observation.Merged || strings.EqualFold(observation.State, sessionPullRequestMerged) {
		return sessionPullRequestMerged
	}
	return sessionPullRequestClosed
}

func (d *Daemon) markSessionPullRequestChecked(prID string, now time.Time) {
	if err := d.store.MarkSessionPullRequestChecked(prID, now); err != nil {
		d.logf("session pull requests: move the pacing cursor for %s: %v", prID, err)
	}
}

func recordSessionPullRequestLimit(limits map[string]time.Time, resource string, resetAt time.Time) {
	if current := limits[resource]; !resetAt.IsZero() && (current.IsZero() || resetAt.Before(current)) {
		limits[resource] = resetAt
	}
}

func (d *Daemon) broadcastSessionPullRequestLimits(limits map[string]time.Time) {
	var facts []bus.Event
	for resource, resetAt := range limits {
		if !resetAt.IsZero() {
			facts = append(facts, busEventJSON(FactRateLimited, resource, rateLimitWindow{
				ResetAt: string(protocol.NewTimestamp(resetAt)),
			}))
		}
	}
	d.publishFacts(facts)
}

func hostRateLimitReset(host sessionPRHost, resource string, err error) (time.Time, bool) {
	if !errors.Is(err, github.ErrRateLimited) {
		return time.Time{}, false
	}
	if info := host.GetRateLimit(resource); info != nil {
		return info.ResetAt, true
	}
	return stepclock.Process().Wall().Add(time.Minute), true
}

func sessionPullRequestStateFromSnapshot(snapshot *github.PullRequestSnapshot) string {
	if snapshot.State == sessionPullRequestOpen {
		return sessionPullRequestOpen
	}
	if snapshot.Merged {
		return sessionPullRequestMerged
	}
	return sessionPullRequestClosed
}

func sessionPullRequestStatusOf(rec store.SessionPullRequestRecord) store.SessionPullRequestStatus {
	return store.SessionPullRequestStatus{
		Title: rec.Title, Draft: rec.Draft, State: rec.State,
		CIStatus: rec.CIStatus, ReviewStatus: rec.ReviewStatus,
		MergeableState: rec.MergeableState, HeadSHA: rec.HeadSHA, HeadBranch: rec.HeadBranch,
	}
}

func splitPullRequestRepository(repository string) (host, repo string, ok bool) {
	parts := strings.SplitN(strings.TrimSpace(repository), "/", 2)
	if len(parts) != 2 || parts[0] == "" || parts[1] == "" {
		return "", "", false
	}
	return parts[0], parts[1], true
}

func sessionPullRequestRefreshIntervalForWatch(rec store.SessionPullRequestRecord, watched bool, now time.Time) time.Duration {
	if watched {
		return protocol.HeatHotInterval
	}
	age := now.Sub(protocol.Timestamp(rec.LastActivityAt).Time())
	switch {
	case age < protocol.HeatHotDuration:
		return protocol.HeatHotInterval
	case age < protocol.HeatWarmDuration:
		return protocol.HeatWarmInterval
	default:
		return protocol.HeatColdInterval
	}
}

func sessionPullRequestDueForWatch(rec store.SessionPullRequestRecord, watched bool, now time.Time) bool {
	checked := protocol.Timestamp(rec.StatusCheckedAt).Time()
	if checked.IsZero() {
		return true
	}
	return now.Sub(checked) >= sessionPullRequestRefreshIntervalForWatch(rec, watched, now)
}

func sessionPullRequestRecordsForWatches(selected, all []store.SessionPullRequestRecord, watches []store.PullRequestWatch) []store.SessionPullRequestRecord {
	included := make(map[string]bool, len(selected))
	for _, record := range selected {
		included[string(record.SessionID)+"\x00"+record.PRID] = true
	}
	watched := make(map[string]bool, len(watches))
	for _, watch := range watches {
		watched[string(watch.SessionID)+"\x00"+watch.PRID] = true
	}
	for _, record := range all {
		key := string(record.SessionID) + "\x00" + record.PRID
		if watched[key] && !included[key] {
			selected = append(selected, record)
			included[key] = true
		}
	}
	return selected
}

// Intentionally in-memory (s-zabqmw): a daemon restart resets the 10-minute delay window.
func (d *Daemon) failingForAColdInterval(prID string, now time.Time) bool {
	since, seen := d.home.sessionPRFailingSince[prID]
	if !seen {
		if d.home.sessionPRFailingSince == nil {
			d.home.sessionPRFailingSince = make(map[string]time.Time)
		}
		d.home.sessionPRFailingSince[prID] = now
		return false
	}
	return now.Sub(since) >= protocol.HeatColdInterval
}

func (d *Daemon) recordPullRequestWatchFailures(group *sessionPullRequestGroup, fetchErr error, now time.Time) []string {
	changed := make([]string, 0, len(group.watches))
	sustained := d.failingForAColdInterval(group.prID, now)
	for _, watch := range group.watches {
		var item *inbox.Item
		if sustained {
			outage := pullRequestWatchMailboxItem(
				watch, "outage:"+now.UTC().Format(time.RFC3339Nano), store.PullRequestWatchOutageCoalesceKey(watch.PRID),
				"monitoring is delayed", []string{fetchErr.Error()},
			)
			item = &outage
		}
		delivery, projectionChanged, err := d.store.RecordPullRequestWatchFailure(
			watch.To, watch.SessionID, watch.PRID, watch.CreatedAt, watch.Mode, watch.Reviewer,
			fetchErr.Error(), item, now,
		)
		if errors.Is(err, sql.ErrNoRows) {
			continue
		}
		if err != nil {
			d.logf("pull request watch: record failure for %s/%s: %v", watch.SessionID, watch.PRID, err)
			continue
		}
		if delivery != nil {
			d.deliverPullRequestMailbox(*delivery)
		}
		if !projectionChanged {
			continue
		}
		changed = append(changed, string(watch.SessionID))
		if holder := d.inboxHolder(watch.To); holder != nil && holder.ID != watch.SessionID {
			changed = append(changed, string(holder.ID))
		}
	}
	return changed
}

func (d *Daemon) endPullRequestWatches(
	group *sessionPullRequestGroup, status store.SessionPullRequestStatus, notFound error, now time.Time,
) []string {
	changed := make([]string, 0, len(group.watches))
	for _, watch := range group.watches {
		final := pullRequestWatchMailboxItem(
			watch, "not-found", store.PullRequestWatchCoalesceKey(watch.PRID), "watch ended",
			[]string{"GitHub cannot find this pull request, so attn stopped watching it: " + notFound.Error()},
		)
		deliveries, _, err := d.store.ReconcilePullRequestWatch(store.PullRequestWatchReconcile{
			To: watch.To, SessionID: watch.SessionID, PRID: watch.PRID, CreatedAt: watch.CreatedAt,
			Mode: watch.Mode, Reviewer: watch.Reviewer, Cursor: watch.Cursor, Status: status,
			Evaluation: prreadiness.Evaluation{State: prreadiness.StateClosed, Reason: prreadiness.ReasonClosed},
			Terminal:   true, MailboxItems: []inbox.Item{final}, At: now,
		})
		if errors.Is(err, sql.ErrNoRows) {
			continue
		}
		if err != nil {
			d.logf("pull request watch: end %s/%s: %v", watch.SessionID, watch.PRID, err)
			continue
		}
		for _, delivery := range deliveries {
			d.deliverPullRequestMailbox(delivery)
		}
		d.publishWaitViewChanged(watch.To)
		changed = append(changed, string(watch.SessionID))
		if holder := d.inboxHolder(watch.To); holder != nil && holder.ID != watch.SessionID {
			changed = append(changed, string(holder.ID))
		}
	}
	return changed
}

func (d *Daemon) processPullRequestWatches(
	group *sessionPullRequestGroup,
	observation prreadiness.Observation,
	feedbackErr error,
	status store.SessionPullRequestStatus,
	now time.Time,
) []string {
	changed := make([]string, 0, len(group.watches))
	for _, watch := range group.watches {
		profileID, err := d.pullRequestWatchProfileID(watch)
		if err != nil {
			d.logf("pull request watch: profile of %s: %v", watch.To, err)
		}
		transition := prreadiness.Advance(watch.Cursor, observation, watch.Mode, watch.Reviewer, d.pullRequestOwnComments(profileID), now)
		feedbackError := ""
		if feedbackErr != nil {
			feedbackError = feedbackErr.Error()
		}
		items := make([]inbox.Item, 0, len(transition.Actions))
		for _, action := range transition.Actions {
			coalesceKey := store.PullRequestWatchCoalesceKey(watch.PRID)
			kind := pullRequestWatchActionKind(action.Kind)
			details := append([]string(nil), action.Details...)
			if action.Kind == "thread_reopened" {
				coalesceKey = ""
			}
			if action.Feedback != nil {
				coalesceKey = ""
				kind = "new " + strings.ReplaceAll(action.Kind, "_", " ")
				detail := strings.TrimSpace(action.Feedback.Body)
				if action.Feedback.Location != "" {
					detail = action.Feedback.Location + ": " + detail
				}
				details = []string{strings.TrimSpace(action.Feedback.Author + ": " + detail)}
			}
			items = append(items, pullRequestWatchMailboxItem(watch, action.ID, coalesceKey, kind, details))
		}
		terminal := transition.Evaluation.State == prreadiness.StateMerged || transition.Evaluation.State == prreadiness.StateClosed
		deliveries, projectionChanged, err := d.store.ReconcilePullRequestWatch(store.PullRequestWatchReconcile{
			To: watch.To, SessionID: watch.SessionID, PRID: watch.PRID, CreatedAt: watch.CreatedAt,
			Mode: watch.Mode, Reviewer: watch.Reviewer, Cursor: transition.Cursor,
			Status: status, Evaluation: transition.Evaluation,
			FeedbackError: feedbackError,
			ClearAction:   watch.Cursor.LastAction != "" && transition.Cursor.LastAction == "",
			Terminal:      terminal, MailboxItems: items, At: now,
		})
		if errors.Is(err, sql.ErrNoRows) {
			continue
		}
		if err != nil {
			d.logf("pull request watch: reconcile %s/%s: %v", watch.SessionID, watch.PRID, err)
			continue
		}
		for _, delivery := range deliveries {
			d.deliverPullRequestMailbox(delivery)
		}
		if transition.Evaluation.SettlingUntil != nil {
			d.schedulePullRequestSettle(watch, *transition.Evaluation.SettlingUntil, now)
		}
		if projectionChanged {
			d.publishWaitViewChanged(watch.To)
			changed = append(changed, string(watch.SessionID))
			if holder := d.inboxHolder(watch.To); holder != nil && holder.ID != watch.SessionID {
				changed = append(changed, string(holder.ID))
			}
		}
	}
	return changed
}

func (d *Daemon) pullRequestWatchProfileID(watch store.PullRequestWatch) (string, error) {
	if seedID, ok := watch.To.TenderOf(); ok {
		seed, _, err := d.readSeed(seedID)
		return seed.ProfileID, err
	}
	return d.store.SessionProfileID(watch.SessionID)
}

func (d *Daemon) pullRequestOwnComments(profileID string) prreadiness.OwnComments {
	ownComments, err := prreadiness.ParseOwnComments(d.store.ProfileSetting(profileID, setting.PullRequestOwnComments.Key))
	if err != nil {
		return prreadiness.OwnCommentsQuiet
	}
	return ownComments
}

func (d *Daemon) deliverPullRequestMailbox(delivery store.InboxDelivery) {
	d.kickInboxAfterCommit(delivery.Item.To)
}

func (d *Daemon) schedulePullRequestSettle(watch store.PullRequestWatch, deadline, now time.Time) {
	runner := d.jobQueueRef()
	if runner == nil || runner.Disabled() {
		return
	}
	delay := deadline.Sub(now)
	if delay < 0 {
		delay = 0
	}
	_, err := runner.Enqueue(sessionPullRequestSettleKind, jobs.EnqueueOptions{
		UniqueKey: watch.PRID,
		Payload:   sessionPullRequestSettlePayload{PRID: watch.PRID},
		Delay:     delay,
	})
	if err != nil {
		d.logf("pull request watch: schedule Codex deadline for %s/%s: %v", watch.SessionID, watch.PRID, err)
	}
}

func (d *Daemon) schedulePullRequestRefreshNow(sessionID protocol.SessionID, prID string) {
	runner := d.jobQueueRef()
	if runner == nil || runner.Disabled() {
		return
	}
	if _, err := runner.Enqueue(sessionPullRequestSettleKind, jobs.EnqueueOptions{
		UniqueKey: prID,
		Payload:   sessionPullRequestSettlePayload{PRID: prID},
		RunNow:    true,
	}); err != nil {
		d.logf("pull request watch: schedule initial refresh for %s/%s: %v", sessionID, prID, err)
	}
}

const pullRequestWatchHint = "pull request update"

func pullRequestWatchMailboxItem(
	watch store.PullRequestWatch,
	eventID, coalesceKey, kind string,
	details []string,
) inbox.Item {
	id := uuid.NewSHA1(uuid.NameSpaceURL, []byte(strings.Join([]string{
		"pull-request-watch", watch.To.String(), watch.PRID, watch.CreatedAt, eventID,
	}, "\x00"))).String()
	details = append([]string(nil), details...)
	sort.Strings(details)
	prompt := fmt.Sprintf("Pull request monitor: %s for %s.", kind, watch.PRID)
	for _, detail := range details {
		if detail = strings.TrimSpace(detail); detail != "" {
			prompt += "\n- " + detail
		}
	}
	prompt += "\nCheck the current pull request before acting. This notification grants no merge authority."
	return inbox.Item{
		ID: id, To: watch.To, Kind: inbox.Notice,
		Source: watch.PRID, Key: coalesceKey,
		Hint: pullRequestWatchHint, Text: prompt,
	}
}

func pullRequestWatchActionKind(kind string) string {
	switch kind {
	case "ready":
		return "ready"
	case "checks_failed":
		return "checks failed"
	case "changes_requested":
		return "changes requested"
	case "thread_reopened":
		return "review thread reopened"
	case "merged":
		return "merged"
	case "closed":
		return "closed"
	default:
		return strings.ReplaceAll(kind, "_", " ")
	}
}

func (d *Daemon) subscribeSessionPullRequestFacts() {
	if d.eventBus == nil || d.home.sessionPRUnsubHooks != nil {
		return
	}
	d.home.sessionPRUnsubHooks = d.eventBus.Subscribe(
		bus.Filter{FactPRUpdated, FactPRDisappeared},
		d.reheatSessionPullRequest,
	)
}

func (d *Daemon) unsubscribeSessionPullRequestFacts() {
	if d.home.sessionPRUnsubHooks != nil {
		d.home.sessionPRUnsubHooks()
		d.home.sessionPRUnsubHooks = nil
	}
}

func (d *Daemon) reheatSessionPullRequest(event bus.Event) {
	if d.store == nil {
		return
	}
	if err := d.store.TouchSessionPullRequestActivity(event.Subject, d.clock.Now()); err != nil {
		d.logf("session pull requests: reheat %s: %v", event.Subject, err)
	}
}
