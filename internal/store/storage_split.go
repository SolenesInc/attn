package store

import (
	"database/sql"
	"errors"
	"fmt"
	"io"
	"log"
	"os"
	"path/filepath"
	"slices"
)

const (
	HomeDBFileName                      = "home.db"
	legacyAttnDBFileName                = "attn.db"
	moveDisabledPluginsMigrationVersion = 1797856073771225
)

func hasSplitMigration() bool {
	return slices.ContainsFunc(allMigrations(), func(m migration) bool {
		return m.version == splitStorageMigrationVersion
	})
}

func fileExists(path string) bool {
	_, err := os.Stat(path)
	return err == nil
}

func removeSQLiteFiles(path string) {
	for _, suffix := range []string{"", "-wal", "-shm", "-journal"} {
		_ = os.Remove(path + suffix)
	}
}

func copyFilePrivate(src, dst string) error {
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(dst, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o600)
	if err != nil {
		return err
	}
	_, err = io.Copy(out, in)
	if closeErr := out.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		_ = os.Remove(dst)
		return err
	}
	return os.Chmod(dst, 0o600)
}

func migrateLegacySingleDB(dbPath string) (SchemaUpgrade, bool, error) {
	if dbPath == "" || dbPath == ":memory:" || filepath.Base(dbPath) != HomeDBFileName || fileExists(dbPath) {
		return SchemaUpgrade{}, false, nil
	}
	dir := filepath.Dir(dbPath)
	legacyPath := filepath.Join(dir, legacyAttnDBFileName)
	if !fileExists(legacyPath) {
		return SchemaUpgrade{}, false, nil
	}
	if err := refuseUnsupportedSchema(legacyPath); err != nil {
		return SchemaUpgrade{DatabasePath: dbPath, To: LatestSchemaVersion()}, false, err
	}

	stagingHome := dbPath + ".migrating"
	stagingMachine := MachineDBPath(dbPath) + ".migrating"
	stagingMirror := MirrorDBPath(dbPath) + ".migrating"
	removeSQLiteFiles(stagingHome)
	removeSQLiteFiles(stagingMachine)
	removeSQLiteFiles(stagingMirror)
	defer func() {
		removeSQLiteFiles(stagingHome)
		removeSQLiteFiles(stagingMachine)
		removeSQLiteFiles(stagingMirror)
	}()

	for _, suffix := range []string{"", "-wal", "-shm", "-journal"} {
		if suffix != "" && !fileExists(legacyPath+suffix) {
			continue
		}
		if err := copyFilePrivate(legacyPath+suffix, stagingHome+suffix); err != nil {
			return SchemaUpgrade{DatabasePath: dbPath, To: LatestSchemaVersion()}, false, fmt.Errorf("stage legacy %s: %w", legacyPath+suffix, err)
		}
	}

	db, writes, err := openSQLite(stagingHome)
	if err != nil {
		return SchemaUpgrade{DatabasePath: dbPath, To: LatestSchemaVersion()}, false, err
	}
	machineTarget := stagingMachine
	useExistingMachine := fileExists(MachineDBPath(dbPath))
	if useExistingMachine {
		machineTarget = MachineDBPath(dbPath)
	}
	machineDB, err := openMachineDB(machineTarget)
	if err != nil {
		_ = db.Close()
		return SchemaUpgrade{DatabasePath: dbPath, To: LatestSchemaVersion()}, false, err
	}

	var mirrorDB *sql.DB
	createdMirror := false
	upgrade, err := upgradeSchemaWithSplit(db, dbPath, machineDB, func() (*sql.DB, error) {
		if mirrorDB != nil {
			return mirrorDB, nil
		}
		m, err := openMirrorDB(stagingMirror, writes)
		if err != nil {
			return nil, err
		}
		mirrorDB = m
		createdMirror = true
		return m, nil
	})
	closeErr := db.Close()
	if mErr := machineDB.Close(); closeErr == nil {
		closeErr = mErr
	}
	if mirrorDB != nil {
		if mErr := mirrorDB.Close(); closeErr == nil {
			closeErr = mErr
		}
	}
	if err != nil {
		return upgrade, false, err
	}
	if closeErr != nil {
		return upgrade, false, closeErr
	}

	if !useExistingMachine {
		if err := os.Rename(stagingMachine, MachineDBPath(dbPath)); err != nil {
			return upgrade, false, fmt.Errorf("install migrated machine.db: %w", err)
		}
	}
	if createdMirror && !fileExists(MirrorDBPath(dbPath)) {
		if err := os.Rename(stagingMirror, MirrorDBPath(dbPath)); err != nil {
			return upgrade, false, fmt.Errorf("install migrated mirror.db: %w", err)
		}
	}
	if err := os.Rename(stagingHome, dbPath); err != nil {
		return upgrade, false, fmt.Errorf("install migrated home.db: %w", err)
	}
	removeSQLiteFiles(legacyPath)
	log.Printf("[store] migrated legacy %s into %s + %s (backup: %s)", legacyPath, dbPath, MachineDBPath(dbPath), upgrade.BackupPath)
	return upgrade, true, nil
}

func upgradeSchemaWithSplit(db *sql.DB, dbPath string, machineDB *sql.DB, getMirrorDB func() (*sql.DB, error)) (SchemaUpgrade, error) {
	upgrade := SchemaUpgrade{DatabasePath: dbPath, To: LatestSchemaVersion()}
	history, err := readMigrationHistory(db)
	if err != nil {
		return upgrade, fmt.Errorf("getting schema version: %w", err)
	}
	upgrade.From = history.recorded
	pending := history.pending(upgrade.To)
	if len(pending) == 0 {
		return upgrade, nil
	}
	backupVersion := max(history.recorded, history.legacy)
	if backupVersion > 0 && dbPath != "" && dbPath != ":memory:" {
		backup, err := backupPreMigration(db, dbPath, backupVersion)
		if err != nil {
			return upgrade, fmt.Errorf("backing up %s before upgrading schema v%d to v%d: %w", dbPath, backupVersion, upgrade.To, err)
		}
		upgrade.BackupPath = backup
		log.Printf("[store] pre-migration backup written to %s (schema v%d -> v%d)", backup, backupVersion, upgrade.To)
	}

	needsSplit := slices.ContainsFunc(pending, func(m migration) bool {
		return m.version == splitStorageMigrationVersion
	})
	needsDisabledPluginsMove := slices.ContainsFunc(pending, func(m migration) bool {
		return m.version == moveDisabledPluginsMigrationVersion
	})
	if !needsSplit || machineDB == nil {
		if needsDisabledPluginsMove && machineDB != nil {
			if err := exportDisabledPluginsToMachine(db, machineDB); err != nil {
				return upgrade, fmt.Errorf("exporting disabled_plugins to machine.db: %w", err)
			}
		}
		if err := applyPendingMigrations(db, history, upgrade.To); err != nil {
			return upgrade, err
		}
		return upgrade, nil
	}

	if len(history.pending(splitStorageMigrationVersion-1)) > 0 {
		if err := applyPendingMigrations(db, history, splitStorageMigrationVersion-1); err != nil {
			return upgrade, err
		}
		history, err = readMigrationHistory(db)
		if err != nil {
			return upgrade, fmt.Errorf("re-reading schema version before storage split: %w", err)
		}
	}

	if err := exportMachineDataFromLegacy(db, machineDB); err != nil {
		return upgrade, fmt.Errorf("exporting machine.db during storage split: %w", err)
	}
	if needsDisabledPluginsMove {
		if err := exportDisabledPluginsToMachine(db, machineDB); err != nil {
			return upgrade, fmt.Errorf("exporting disabled_plugins to machine.db: %w", err)
		}
	}

	hasMirror, err := hasLegacyMirrorRows(db)
	if err != nil {
		return upgrade, fmt.Errorf("checking copied rows during storage split: %w", err)
	}
	if hasMirror {
		mirrorDB, err := getMirrorDB()
		if err != nil {
			return upgrade, fmt.Errorf("opening mirror.db during storage split: %w", err)
		}
		if err := exportMirrorDataFromLegacy(db, mirrorDB); err != nil {
			return upgrade, fmt.Errorf("exporting mirror.db during storage split: %w", err)
		}
	}

	if err := applyPendingMigrations(db, history, upgrade.To); err != nil {
		return upgrade, err
	}
	return upgrade, nil
}

func openUpgradedStore(dbPath string) (*sql.DB, *sql.DB, *sql.DB, *tableWrites, SchemaUpgrade, error) {
	splitEnabled := hasSplitMigration()
	var legacyUpgrade SchemaUpgrade
	migratedLegacy := false
	if splitEnabled {
		var err error
		legacyUpgrade, migratedLegacy, err = migrateLegacySingleDB(dbPath)
		if err != nil {
			return nil, nil, nil, nil, legacyUpgrade, err
		}
	}

	if !splitEnabled {
		db, writes, upgrade, err := openUpgradedDB(dbPath)
		return db, nil, nil, writes, upgrade, err
	}
	if err := refuseUnsupportedSchema(dbPath); err != nil {
		return nil, nil, nil, nil, SchemaUpgrade{DatabasePath: dbPath, To: LatestSchemaVersion()}, err
	}

	machinePath := MachineDBPath(dbPath)
	machineDB, err := openMachineDB(machinePath)
	if err != nil {
		return nil, nil, nil, nil, SchemaUpgrade{DatabasePath: dbPath, To: LatestSchemaVersion()}, err
	}

	existingIdent, hasMachineIdent, err := readMachineIdentity(machineDB)
	if err != nil {
		_ = machineDB.Close()
		return nil, nil, nil, nil, SchemaUpgrade{DatabasePath: dbPath, To: LatestSchemaVersion()}, err
	}

	upgrade := SchemaUpgrade{DatabasePath: dbPath, To: LatestSchemaVersion()}
	db, writes, err := openSQLite(dbPath)
	if err != nil {
		_ = machineDB.Close()
		return nil, nil, nil, nil, upgrade, err
	}

	var mirrorDB *sql.DB
	openMirror := func() (*sql.DB, error) {
		if mirrorDB != nil {
			return mirrorDB, nil
		}
		m, err := openMirrorDB(MirrorDBPath(dbPath), writes)
		if err != nil {
			return nil, err
		}
		mirrorDB = m
		return m, nil
	}

	empty, err := isEmptyDatabase(db)
	if err != nil {
		_ = db.Close()
		_ = machineDB.Close()
		return nil, nil, nil, nil, upgrade, err
	}
	if empty {
		if err := copyMigratedSchemaWithIdentity(db, existingIdent.id, existingIdent.name); err != nil {
			_ = db.Close()
			_ = machineDB.Close()
			return nil, nil, nil, nil, upgrade, err
		}
	}

	upgrade, err = upgradeSchemaWithSplit(db, dbPath, machineDB, openMirror)
	if err != nil {
		_ = db.Close()
		_ = machineDB.Close()
		if mirrorDB != nil {
			_ = mirrorDB.Close()
		}
		return nil, nil, nil, nil, upgrade, err
	}
	if migratedLegacy {
		upgrade = legacyUpgrade
	}

	if !hasMachineIdent {
		if ident, ok, err := readHomeSelfIdentity(db); err != nil {
			_ = db.Close()
			_ = machineDB.Close()
			if mirrorDB != nil {
				_ = mirrorDB.Close()
			}
			return nil, nil, nil, nil, upgrade, err
		} else if ok {
			if err := seedMachineIdentity(machineDB, ident); err != nil {
				_ = db.Close()
				_ = machineDB.Close()
				if mirrorDB != nil {
					_ = mirrorDB.Close()
				}
				return nil, nil, nil, nil, upgrade, err
			}
		}
	}

	if mirrorDB == nil && dbPath != ":memory:" && fileExists(MirrorDBPath(dbPath)) {
		if _, err := openMirror(); err != nil {
			_ = db.Close()
			_ = machineDB.Close()
			return nil, nil, nil, nil, upgrade, err
		}
	}

	return db, machineDB, mirrorDB, writes, upgrade, nil
}

func openCurrentStore(dbPath string) (*sql.DB, *sql.DB, *sql.DB, *tableWrites, error) {
	db, writes, err := openCurrentDB(dbPath)
	if err != nil {
		return nil, nil, nil, nil, err
	}
	if !hasSplitMigration() {
		return db, nil, nil, writes, nil
	}
	machinePath := MachineDBPath(dbPath)
	machineDB, err := openMachineDB(machinePath)
	if err != nil {
		_ = db.Close()
		return nil, nil, nil, nil, err
	}
	var mirrorDB *sql.DB
	if dbPath != ":memory:" && fileExists(MirrorDBPath(dbPath)) {
		mirrorDB, err = openMirrorDB(MirrorDBPath(dbPath), writes)
		if err != nil {
			_ = db.Close()
			_ = machineDB.Close()
			return nil, nil, nil, nil, err
		}
	}
	return db, machineDB, mirrorDB, writes, nil
}

func legacyFallbackDBPath(dbPath string) string {
	if dbPath == "" || dbPath == ":memory:" || filepath.Base(dbPath) != HomeDBFileName {
		return ""
	}
	legacy := filepath.Join(filepath.Dir(dbPath), legacyAttnDBFileName)
	if fileExists(legacy) {
		return legacy
	}
	return ""
}

func checkSchemaPath(dbPath string) (string, bool, error) {
	if _, err := os.Stat(dbPath); errors.Is(err, os.ErrNotExist) {
		if legacy := legacyFallbackDBPath(dbPath); legacy != "" {
			return legacy, true, nil
		}
		return "", false, nil
	} else if err != nil {
		return "", false, fmt.Errorf("checking the database at %s: %w", dbPath, err)
	}
	return dbPath, true, nil
}
