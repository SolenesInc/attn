package daemon

import (
	"context"
	"os"
	"path/filepath"
	"time"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) backupDir() string {
	return filepath.Join(d.dataRoot, "backups")
}

const backupTimer stepclock.Name = "daemon-backup"

func (d *Daemon) backUpAtStart() {
	d.performDatabaseBackup()
	d.life.Go("runDatabaseBackupLoop", d.runDatabaseBackupLoop)
}

func (d *Daemon) runDatabaseBackupLoop() {
	d.every(backupTimer, backupInterval, d.performDatabaseBackup)
}

func (d *Daemon) every(name stepclock.Name, interval time.Duration, tick func()) {
	timer := d.clock.NewTimer(name, interval)
	defer timer.Stop()
	for {
		select {
		case <-d.life.Done():
			return
		case <-timer.C():
			tick()
			timer.Reset(interval)
		}
	}
}

func (d *Daemon) startPermanentMaintenance() {
	d.goHeld("backUpAtStart", func(context.Context) { d.backUpAtStart() })
	d.life.Go("runReleaseCheckLoop", d.runReleaseCheckLoop)
	d.life.Go("runMachineLoadLoop", d.runMachineLoadLoop)
	d.life.Go("reportLoudProducersAtStart", d.eventBus.ReportLoudProducers)
}

func (d *Daemon) performDatabaseBackup() {
	defer func() {
		if r := recover(); r != nil {
			d.logf("database backup panicked: %v", r)
		}
	}()

	homeCtx, ok := d.home.Context()
	if !ok || d.store == nil {
		return
	}

	pausepoint.At(pausepoint.DatabaseBackupStarting)
	path, err := d.store.Home().BackupNow(homeCtx, d.backupDir())
	pausepoint.Done(pausepoint.DatabaseBackupCopied, err)
	if err != nil {
		d.logf("database backup failed: %v", err)
		return
	}
	d.logf("database backup written to %s", path)
	d.backUpChatLog(homeCtx, path)

	d.home.lastBackupMu.Lock()
	d.home.lastBackupAt = d.clock.Now().UTC()
	d.home.lastBackupMu.Unlock()

	d.publishFact(FactBackupWritten, path, nil)
	d.pruneEligibleDatabaseBackups()
}

func (d *Daemon) backUpChatLog(ctx context.Context, attnBackup string) {
	d.chatAgents.mu.Lock()
	log := d.chatAgents.log
	d.chatAgents.mu.Unlock()
	if log == nil {
		return
	}
	path := store.ChatLogBackup(attnBackup)
	if err := log.BackupTo(ctx, path); err != nil {
		d.logf("chat log backup failed: %v", err)
		return
	}
	d.logf("chat log backup written to %s", path)
}

func (d *Daemon) pruneEligibleDatabaseBackups() {
	d.pruneDatabaseBackups(nil)
}

func (d *Daemon) pruneDatabaseBackups(protected map[string]struct{}) {
	if err := store.PruneBackups(d.backupDir(), backupKeep, protected); err != nil && !os.IsNotExist(err) {
		d.logf("database backup prune: %v", err)
	}
	if d.store == nil || d.store.DatabasePath() == "" {
		return
	}
	premigrationDir := store.BackupDirForDatabase(d.store.DatabasePath())
	if err := store.PrunePremigrationBackups(premigrationDir, store.PremigrationBackupKeep(), protected); err != nil && !os.IsNotExist(err) {
		d.logf("pre-migration backup prune: %v", err)
	}
}
