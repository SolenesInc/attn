package daemon

import (
	"context"
	"encoding/json"
	"net"
	"os"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/selfupdate"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

const (
	ReleaseCheckTimer    stepclock.Name = "daemon-release-check"
	releaseCheckInterval                = 6 * time.Hour
	releaseLookupTimeout                = 30 * time.Second

	notificationKindReleaseAvailable = "update_available"
)

type releaseAvailability struct {
	mu        sync.Mutex
	available selfupdate.Release
	checkedAt time.Time
	lastError string
}

func (d *Daemon) runReleaseCheckLoop() {
	d.checkLatestRelease()
	d.every(ReleaseCheckTimer, releaseCheckInterval, d.checkLatestRelease)
}

func (d *Daemon) checkLatestRelease() {
	if !d.install().GetsReleases() {
		return
	}
	ctx, cancel := context.WithTimeout(d.life.Context(), releaseLookupTimeout)
	defer cancel()
	latest, err := selfupdate.FindLatest(ctx, buildinfo.ReleaseSource)
	r := &d.releases
	r.mu.Lock()
	r.checkedAt = time.Now()
	if err != nil {
		r.lastError = err.Error()
	} else {
		r.lastError = ""
		r.available = selfupdate.Release{}
		if selfupdate.IsNewer(buildinfo.Version, latest.Version) {
			r.available = latest
		}
	}
	available := r.available.Version
	r.mu.Unlock()
	if err != nil {
		d.logf("release check: %v", err)
	}
	d.offerRelease(available)
	d.publishFact(FactSettingChanged, setting.UpdateAvailableVersion.Key, nil)
}

func (d *Daemon) offerRelease(offered string) {
	existing, err := d.store.ListNotifications("")
	if err != nil {
		d.logf("release offer: list notifications: %v", err)
		return
	}
	for _, n := range existing {
		reached := !selfupdate.IsNewer(buildinfo.Version, n.SourceID)
		replaced := offered != "" && selfupdate.IsNewer(n.SourceID, offered)
		if n.Kind != notificationKindReleaseAvailable || !(reached || replaced) {
			continue
		}
		resolved, err := d.store.ResolveNotification(n.ID, time.Now())
		if err != nil {
			d.logf("release offer: resolve the %s offer: %v", n.SourceID, err)
			continue
		}
		if resolved {
			d.publishFact(FactNotificationRead, n.ID, nil)
		}
	}
	if offered == "" {
		return
	}
	impact := "Update installs attn " + offered + " and restarts attn. Your agents keep running."
	record, created, err := d.store.EnsureNotification(store.NotificationRecord{
		ID:         notificationKindReleaseAvailable + ":" + offered,
		Kind:       notificationKindReleaseAvailable,
		Severity:   store.NotificationInfo,
		Title:      "attn " + offered + " is available",
		Body:       impact,
		Trigger:    "attn's release check found " + offered + ", newer than the installed " + buildinfo.Version + ".",
		Impact:     impact,
		Actions:    []store.NotificationAction{{Kind: notificationActionUpdate, Label: "Update"}},
		SourceKind: "update",
		SourceID:   offered,
	}, time.Now())
	if err != nil {
		d.logf("release offer: offer %s: %v", offered, err)
		return
	}
	if created {
		d.publishFact(FactNotificationCreated, record.ID, nil)
	}
}

func (d *Daemon) install() selfupdate.Install {
	executable, err := os.Executable()
	if err != nil {
		d.logf("update status: locate this executable: %v", err)
	}
	return selfupdate.Detect(selfupdate.Facts{
		Channel:     buildinfo.Channel,
		Fingerprint: buildinfo.SourceFingerprint,
		Repository:  buildinfo.RepositoryPath,
		Instance:    config.Instance(),
		Enrolled:    d.enrollmentStatus().IsOutpost(),
		Executable:  executable,
	})
}

func (d *Daemon) updateStatus() protocol.UpdateStatus {
	install := d.install()
	status := protocol.UpdateStatus{
		Kind:      string(install.Kind),
		Channel:   buildinfo.Channel,
		Version:   buildinfo.Version,
		Commit:    buildinfo.GitCommit,
		BuildTime: buildinfo.BuildTime,
		Dirty:     buildinfo.Dirty,
	}
	if install.Kind == selfupdate.Unknown {
		status.Refusal = protocol.Ptr(install.RefusalNamingChannel().Error())
	}
	r := &d.releases
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.available.Version != "" {
		status.AvailableVersion = protocol.Ptr(r.available.Version)
		status.AvailableURL = protocol.Ptr(r.available.URL)
	}
	if !r.checkedAt.IsZero() {
		status.CheckedAt = protocol.Ptr(r.checkedAt.UTC().Format(time.RFC3339))
	}
	if r.lastError != "" {
		status.CheckError = protocol.Ptr(r.lastError)
	}
	return status
}

func (d *Daemon) addUpdateSettings(settings map[string]any) {
	status := d.updateStatus()
	settings[setting.UpdateInstallKind.Key] = status.Kind
	settings[setting.UpdateCurrentVersion.Key] = status.Version
	settings[setting.UpdateCurrentCommit.Key] = status.Commit
	settings[setting.UpdateAvailableVersion.Key] = protocol.Deref(status.AvailableVersion)
	settings[setting.UpdateAvailableURL.Key] = protocol.Deref(status.AvailableURL)
	settings[setting.UpdateCheckedAt.Key] = protocol.Deref(status.CheckedAt)
	settings[setting.UpdateCheckError.Key] = protocol.Deref(status.CheckError)
}

func (d *Daemon) handleUpdateStatus(ctx context.Context, conn net.Conn) {
	d.answerUpdateStatus(conn, func(status *protocol.UpdateStatus) {
		if origin, remote := OriginOf(ctx); remote {
			status.HomeKind = protocol.Ptr(status.Kind)
			status.Kind = string(selfupdate.Outpost)
			status.Outpost = protocol.Ptr(origin.Name)
		}
	})
}

func (d *Daemon) answerUpdateStatus(conn net.Conn, as func(*protocol.UpdateStatus)) {
	status := d.updateStatus()
	status.Run = d.latestUpdateRunForApp()
	status.FleetPlatforms = d.fleetPlatforms()
	as(&status)
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, UpdateStatus: &status})
}
