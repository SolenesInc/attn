package store

import (
	"database/sql"
	"errors"
	"fmt"
	"log"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profilemigration"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

// LaunchDesktopSetting names an existing desktop, Own for a lazy own launch desktop, or with
// DesktopName a new desktop to create; a numbered DesktopID then gives the new desktop that ⌘ slot.
type LaunchDesktopSetting struct {
	DesktopID   string
	DesktopName string
	Own         bool
}

// LaunchDesktopItem is a crew member or automation and the desktop it starts on. DesktopID is
// empty only before FinishPendingProfileMigration gives an upgraded home's item its own desktop.
type LaunchDesktopItem struct {
	Kind        string
	ID          string
	Name        string
	ProfileID   string
	ProfileName string
	DesktopID   string
	Label       string
	Confirmed   bool
}

func launchDesktopName(tx *sql.Tx, desktop profiles.Desktop) (string, error) {
	if desktop.Name != "" {
		return desktop.Name, nil
	}
	rows, err := tx.Query(`SELECT id, order_key FROM desktops WHERE profile_id = ?`, desktop.ProfileID)
	if err != nil {
		return "", err
	}
	defer rows.Close()
	var siblings []profiles.Desktop
	for rows.Next() {
		var sibling profiles.Desktop
		if err := rows.Scan(&sibling.ID, &sibling.OrderKey); err != nil {
			return "", err
		}
		sibling.ShortcutSlot = profiles.DesktopSlot(sibling.ID)
		siblings = append(siblings, sibling)
	}
	return profiles.DesktopLabel(desktop, siblings), rows.Err()
}

func launchDesktopLabel(name string, slot int) string {
	if slot != 0 {
		return fmt.Sprintf("%d · %s", slot, name)
	}
	return name + " (no ⌘ number)"
}

// LaunchDesktopLabel names a desktop the way launch settings show it.
func (s *Store) LaunchDesktopLabel(desktopID string) (string, error) {
	var label string
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		desktop, err := loadDesktop(tx, desktopID)
		if err != nil {
			return err
		}
		name, err := launchDesktopName(tx, desktop)
		label = launchDesktopLabel(name, desktop.ShortcutSlot)
		return err
	})
	return label, err
}

func loadLaunchItem(tx *sql.Tx, kind, id string) (LaunchDesktopItem, error) {
	item := LaunchDesktopItem{Kind: kind, ID: id}
	var err error
	switch kind {
	case "automation":
		err = tx.QueryRow(`SELECT name,profile_id FROM automation_definitions WHERE id = ? AND deleted_at = ''`, id).Scan(&item.Name, &item.ProfileID)
	case "crew":
		err = tx.QueryRow(`SELECT name,profile_id FROM crew_members WHERE member_key = ?`, id).Scan(&item.Name, &item.ProfileID)
	default:
		return item, profiles.Errorf(profiles.CodeInvalid, "unknown launch desktop kind %q", kind)
	}
	if errors.Is(err, sql.ErrNoRows) {
		return item, profiles.Errorf(profiles.CodeNotFound, "%s %q does not exist", kind, id)
	}
	if err != nil {
		return item, err
	}
	if err := tx.QueryRow(`SELECT name FROM profiles WHERE id = ?`, item.ProfileID).Scan(&item.ProfileName); err != nil {
		return item, err
	}
	found, err := rowFound(tx.QueryRow(`SELECT desktop_id,confirmed FROM launch_desktops WHERE kind = ? AND item_id = ?`, kind, id), &item.DesktopID, &item.Confirmed)
	if err != nil {
		return item, err
	}
	if !found {
		item.Label = item.Name + " (new)"
		return item, nil
	}
	desktop, err := loadDesktop(tx, item.DesktopID)
	if err != nil {
		return item, err
	}
	name, err := launchDesktopName(tx, desktop)
	item.Label = launchDesktopLabel(name, desktop.ShortcutSlot)
	return item, err
}

func loadCurrentLaunchItem(tx *sql.Tx, kind, id string) (LaunchDesktopItem, error) {
	item, err := loadLaunchItem(tx, kind, id)
	if item.DesktopID != "" && profiles.IsNotFound(err) {
		item.Label = launchDesktopLabel(item.Name, profiles.DesktopSlot(item.DesktopID))
		return item, nil
	}
	return item, err
}

func currentLaunchItems(tx *sql.Tx) ([]LaunchDesktopItem, error) {
	items := []LaunchDesktopItem{}
	for _, query := range launchItemQueries {
		ids, err := queryColumn[string](tx, query[1])
		if err != nil {
			return nil, err
		}
		for _, id := range ids {
			item, err := loadCurrentLaunchItem(tx, query[0], id)
			if err != nil {
				return nil, err
			}
			items = append(items, item)
		}
	}
	return items, nil
}

func saveLaunchSetting(tx *sql.Tx, now string, kind, id string, setting LaunchDesktopSetting, bumpAutomationRevision bool) error {
	if kind == "automation" {
		var member string
		if err := tx.QueryRow(`SELECT COALESCE(json_extract(spec_json, '$.member'), '') FROM automation_definitions WHERE id = ? AND deleted_at = ''`, id).Scan(&member); err != nil && !errors.Is(err, sql.ErrNoRows) {
			return err
		}
		if member != "" {
			return profiles.Errorf(profiles.CodeInvalid, "an automation that messages a member opens no desktop")
		}
	}
	item, err := loadCurrentLaunchItem(tx, kind, id)
	if err != nil {
		return err
	}
	desktopID := setting.DesktopID
	if setting.Own {
		desktopID = newProfileEntityID("desktop")
	} else if name := strings.TrimSpace(setting.DesktopName); name != "" {
		desktop, err := insertDesktop(tx, now, item.ProfileID, name, profiles.DesktopSlot(desktopID))
		if err != nil {
			return err
		}
		desktopID = desktop.ID
	} else if desktopID == "" || desktopID != item.DesktopID {
		if _, err := loadLaunchDesktop(tx, profiles.Profile{ID: item.ProfileID}, desktopID); err != nil {
			return err
		}
		if desktopID != "" {
			if _, err := tx.Exec(`UPDATE desktops SET ephemeral = 0 WHERE id = ?`, desktopID); err != nil {
				return err
			}
		}
	}
	if kind == "automation" && bumpAutomationRevision && desktopID != item.DesktopID {
		if _, err := tx.Exec(`UPDATE automation_definitions SET revision = revision + 1 WHERE id = ?`, id); err != nil {
			return err
		}
	}
	_, err = tx.Exec(`INSERT INTO launch_desktops(kind,item_id,desktop_id,confirmed) VALUES (?,?,?,1)
		ON CONFLICT(kind,item_id) DO UPDATE SET desktop_id = excluded.desktop_id, confirmed = 1`, kind, id, desktopID)
	return err
}

// startOnOwnDesktop gives a new item its own unslotted launch desktop binding, created lazily on
// first launch. Before an upgraded home's migration finishes, FinishPendingProfileMigration does
// it instead.
func startOnOwnDesktop(tx *sql.Tx, kind, id string) error {
	var reviewed bool
	if err := tx.QueryRow(`SELECT launch_review_complete FROM profile_migration WHERE id = 1`).Scan(&reviewed); err != nil || !reviewed {
		return err
	}
	return createOwnLaunchDesktop(tx, kind, id, false)
}

func createOwnLaunchDesktop(tx *sql.Tx, kind, id string, confirmed bool) error {
	item, err := loadCurrentLaunchItem(tx, kind, id)
	if err != nil || item.DesktopID != "" {
		return err
	}
	desktopID := newProfileEntityID("desktop")
	_, err = tx.Exec(`INSERT INTO launch_desktops(kind,item_id,desktop_id,confirmed) VALUES (?,?,?,?)`, kind, id, desktopID, confirmed)
	return err
}

func (s *Store) LaunchDesktopItem(kind, id string) (LaunchDesktopItem, error) {
	var item LaunchDesktopItem
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		var err error
		item, err = loadCurrentLaunchItem(tx, kind, id)
		return err
	})
	return item, err
}

func markEphemeralDesktops(tx *sql.Tx, profileID string, desktops []profiles.Desktop) error {
	if len(desktops) == 0 {
		return nil
	}
	has, err := columnExists(tx, "desktops", "ephemeral")
	if err != nil || !has {
		return err
	}
	ids, err := queryColumn[string](tx, `SELECT id FROM desktops WHERE profile_id = ? AND ephemeral != 0`, profileID)
	if err != nil {
		return err
	}
	if len(ids) == 0 {
		return nil
	}
	ephemeral := make(map[string]struct{}, len(ids))
	for _, id := range ids {
		ephemeral[id] = struct{}{}
	}
	for i := range desktops {
		_, desktops[i].Ephemeral = ephemeral[desktops[i].ID]
	}
	return nil
}

func loadDesktopEphemeral(tx *sql.Tx, desktop *profiles.Desktop) error {
	has, err := columnExists(tx, "desktops", "ephemeral")
	if err != nil || !has {
		return err
	}
	var ephemeral int
	if err := tx.QueryRow(`SELECT ephemeral FROM desktops WHERE id = ?`, desktop.ID).Scan(&ephemeral); err != nil {
		return err
	}
	desktop.Ephemeral = ephemeral != 0
	return nil
}

func (s *Store) LaunchDesktopChoices(kind, id string) (LaunchDesktopItem, []profiles.Desktop, error) {
	var item LaunchDesktopItem
	var desktops []profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		var err error
		item, err = loadCurrentLaunchItem(tx, kind, id)
		if err != nil {
			return err
		}
		desktops, err = profileDesktops(tx, item.ProfileID)
		if err != nil {
			return err
		}
		desktops = s.listedDesktops(desktops)
		return markEphemeralDesktops(tx, item.ProfileID, desktops)
	})
	return item, desktops, err
}

func (s *Store) SetLaunchDesktop(kind, id string, setting LaunchDesktopSetting, facts ...BusEvent) error {
	return s.profilesTx(func(tx *sql.Tx, now string) error {
		if err := saveLaunchSetting(tx, now, kind, id, setting, true); err != nil {
			return err
		}
		_, err := appendBusEventsWith(tx, facts, time.Now())
		return err
	})
}

var launchItemQueries = [][2]string{
	{"automation", `SELECT id FROM automation_definitions WHERE deleted_at = '' AND COALESCE(json_extract(spec_json, '$.member'), '') = '' AND profile_id IN (SELECT id FROM profiles WHERE deleted_at = '') ORDER BY id`},
	{"crew", `SELECT member_key FROM crew_members WHERE retired_at = '' AND profile_id IN (SELECT id FROM profiles WHERE deleted_at = '') ORDER BY member_key`},
}

func placeEveryProfilesRemainder(tx *sql.Tx, now string) error {
	profileIDs, err := queryColumn[string](tx, `SELECT id FROM profiles WHERE deleted_at = ''`)
	if err != nil {
		return err
	}
	for _, id := range profileIDs {
		profile, err := loadLiveProfile(tx, id)
		if err != nil {
			return err
		}
		if err := placeMigrationRemainder(tx, now, profile); err != nil {
			return err
		}
	}
	return nil
}

func launchItemDesktop(tx *sql.Tx, written *documentWrites, now string, profile profiles.Profile, kind, id string) (profiles.Desktop, error) {
	if kind == "" {
		return loadLaunchDesktop(tx, profile, "")
	}
	var desktopID string
	if _, err := rowFound(tx.QueryRow(`SELECT desktop_id FROM launch_desktops WHERE kind = ? AND item_id = ?`, kind, id), &desktopID); err != nil {
		return profiles.Desktop{}, err
	}
	if desktopID == "" {
		return loadLaunchDesktop(tx, profile, "")
	}
	desktop, created, err := loadOrCreateNumberedDesktop(tx, now, profile.ID, desktopID)
	switch {
	case profiles.IsNotFound(err):
		if desktop, err = insertNamedLaunchDesktop(tx, written, now, profile.ID, kind, id, desktopID); err != nil {
			return desktop, err
		}
	case err != nil:
		return desktop, err
	case !created:
		return loadLaunchDesktop(tx, profile, desktopID)
	}
	return desktop, appendLaunchDesktopFacts(tx, desktop.ID)
}

func renameEphemeralLaunchDesktop(tx *sql.Tx, kind, itemID, name string) error {
	trimmed := strings.TrimSpace(name)
	if trimmed == "" {
		return nil
	}
	_, err := tx.Exec(`UPDATE desktops SET name = ? WHERE ephemeral != 0 AND id IN (SELECT desktop_id FROM launch_desktops WHERE kind = ? AND item_id = ?)`, trimmed, kind, itemID)
	return err
}

func insertNamedLaunchDesktop(tx *sql.Tx, written *documentWrites, now, profileID, kind, id, missingDesktopID string) (profiles.Desktop, error) {
	item, err := loadCurrentLaunchItem(tx, kind, id)
	if err != nil {
		return profiles.Desktop{}, err
	}
	desktop, err := insertDesktop(tx, now, profileID, item.Name, 0)
	if err != nil {
		return desktop, err
	}
	if err := tx.QueryRow(`SELECT COUNT(*) = 1 FROM launch_desktops WHERE desktop_id = ?`, missingDesktopID).Scan(&desktop.Ephemeral); err != nil {
		return desktop, err
	}
	if desktop.Ephemeral {
		if _, err := tx.Exec(`UPDATE desktops SET ephemeral = 1 WHERE id = ?`, desktop.ID); err != nil {
			return desktop, err
		}
	}
	return desktop, rebindLaunchDesktop(tx, written, missingDesktopID, desktop.ID)
}

func rebindLaunchDesktop(tx *sql.Tx, written *documentWrites, oldID, newID string) error {
	if _, err := tx.Exec(`UPDATE automation_definitions SET revision = revision + 1
  WHERE id IN (SELECT item_id FROM launch_desktops WHERE kind = 'automation' AND desktop_id = ?)`, oldID); err != nil {
		return err
	}
	schema, table, found, err := readCollectionTx(tx, crew.Namespace, crew.CollectionMembers)
	if err != nil {
		return err
	}
	if found {
		ids, err := queryColumn[string](tx, `SELECT item_id FROM launch_desktops WHERE kind = 'crew' AND desktop_id = ?`, oldID)
		if err != nil {
			return err
		}
		for _, id := range ids {
			doc, exists, err := getDocumentWith(tx, schema.Namespace, schema.Collection, table, id)
			if err != nil {
				return err
			}
			if !exists {
				continue
			}
			write := DocumentWrite{Schema: schema, ID: id, Body: doc.Body, Expected: &doc.Rev}
			fact := DocumentChangedFact(schema.Namespace, schema.Collection, id, false)
			if _, _, err := commitDocumentWritesWith(tx, written, []DocumentCommit{{Write: write, Fact: fact}}, []string{table}, time.Now()); err != nil {
				return err
			}
		}
	}
	_, err = tx.Exec(`UPDATE launch_desktops SET desktop_id = ? WHERE desktop_id = ?`, newID, oldID)
	return err
}

// loadOrCreateNumberedDesktop loads a desktop, creating a missing numbered one
// on its shortcut slot; any other missing desktop is not found.
func loadOrCreateNumberedDesktop(tx *sql.Tx, now, profileID, id string) (profiles.Desktop, bool, error) {
	desktop, err := loadDesktop(tx, id)
	if !profiles.IsNotFound(err) || !profiles.IsNumberedDesktopID(profileID, id) {
		return desktop, false, err
	}
	desktop, err = insertDesktop(tx, now, profileID, "", profiles.DesktopSlot(id))
	return desktop, err == nil, err
}

func (s *Store) PlaceBackgroundSession(sessionID protocol.SessionID, pane profiles.PaneKind, runtimeID protocol.TerminalID, kind string, id string, reopen bool) (profiles.Desktop, string, error) {
	paneID := newProfileEntityID("pane")
	var desktop profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		profileID, err := openSessionProfileID(tx, sessionID)
		if err != nil {
			return err
		}
		profile, err := loadLiveProfile(tx, profileID)
		if err != nil {
			return err
		}
		if reopen {
			var last string
			if err := tx.QueryRow(`SELECT last_desktop_id FROM sessions WHERE id = ?`, sessionID).Scan(&last); err != nil {
				return err
			}
			desktop, _, err = loadOrCreateNumberedDesktop(tx, now, profile.ID, last)
			if profiles.IsNotFound(err) || err == nil && (desktop.ProfileID != profile.ID || s.unlistedHome(desktop)) {
				desktop, err = launchItemDesktop(tx, &s.writes.documents, now, profile, kind, id)
			}
		} else {
			desktop, err = launchItemDesktop(tx, &s.writes.documents, now, profile, kind, id)
		}
		if err == nil && s.unlistedHome(desktop) {
			desktop, err = loadLaunchDesktop(tx, profile, "")
		}
		if err != nil {
			return err
		}
		title, err := sessionLabelTx(tx, sessionID)
		if err != nil {
			return err
		}
		desktop, err = placeSessionInTree(tx, desktop, SessionPlacementRequest{SessionID: sessionID, Kind: pane, RuntimeID: runtimeID, Title: title, Direction: layouttree.DirectionVertical, Status: profiles.PaneStatusReady}, paneID)
		if err != nil {
			return err
		}
		return writeCurrentDesktopArrangement(tx, now, &desktop)
	})
	return desktop, paneID, err
}

func finishLaunchMigration(tx *sql.Tx, view *ProfileMigrationView) error {
	items, err := currentLaunchItems(tx)
	if err != nil {
		return err
	}
	for _, item := range items {
		if err := createOwnLaunchDesktop(tx, item.Kind, item.ID, true); err != nil {
			return err
		}
	}
	if _, err := tx.Exec(`UPDATE launch_desktops SET confirmed = 1`); err != nil {
		return err
	}
	view.State.Phase = profilemigration.PhaseComplete
	if _, err := tx.Exec(`UPDATE profile_migration SET launch_review_complete = 1 WHERE id = 1`); err != nil {
		return err
	}
	return saveMigrationRow(tx, view)
}

func placeMigrationRemainder(tx *sql.Tx, now string, profile profiles.Profile) error {
	ids, err := queryColumn[string](tx, `SELECT id FROM sessions WHERE profile_id = ? AND closed_at = '' AND NOT EXISTS(SELECT 1 FROM desktop_panes WHERE session_id = sessions.id) ORDER BY id`, profile.ID)
	if err != nil {
		return err
	}
	if len(ids) == 0 {
		return nil
	}
	desktop, err := loadLaunchDesktop(tx, profile, "")
	if err != nil {
		return err
	}
	for _, id := range ids {
		desktop, err = placeSessionInTree(tx, desktop, SessionPlacementRequest{SessionID: protocol.SessionID(id), Direction: layouttree.DirectionVertical, Status: profiles.PaneStatusReady}, newProfileEntityID("pane"))
		if err != nil {
			return err
		}
	}
	return writeCurrentDesktopArrangement(tx, now, &desktop)
}

func applyMigration167(tx *sql.Tx, migrationSQL string) error {
	if err := addProfileStampColumns(tx); err != nil {
		return err
	}
	has, err := columnExists(tx, "sessions", "last_desktop_id")
	if err != nil {
		return err
	}
	if !has {
		if _, err := tx.Exec(`ALTER TABLE sessions ADD COLUMN last_desktop_id TEXT NOT NULL DEFAULT ''`); err != nil {
			return err
		}
		if _, err := tx.Exec(`UPDATE sessions SET last_desktop_id = COALESCE((SELECT desktop_id FROM desktop_panes WHERE session_id = sessions.id), '')`); err != nil {
			return err
		}
	}
	has, err = columnExists(tx, "desktops", "empty_since")
	if err != nil {
		return err
	}
	if !has {
		if _, err := tx.Exec(`ALTER TABLE desktops ADD COLUMN empty_since TEXT NOT NULL DEFAULT ''`); err != nil {
			return err
		}
	}
	has, err = columnExists(tx, "profile_migration", "launch_review_complete")
	if err != nil {
		return err
	}
	if !has {
		if _, err := tx.Exec(`ALTER TABLE profile_migration ADD COLUMN launch_review_complete INTEGER NOT NULL DEFAULT 0`); err != nil {
			return err
		}
	}
	_, err = tx.Exec(migrationSQL)
	return err
}

func (s *Store) CommitCrewSettings(w DocumentWrite, fact BusEvent, now time.Time, setting LaunchDesktopSetting, extra ...BusEvent) (DocumentWriteResult, error) {
	table, err := s.documentTable(w.Schema)
	if err != nil {
		return DocumentWriteResult{}, err
	}
	var result DocumentWriteResult
	err = s.profilesTx(func(tx *sql.Tx, stamp string) error {
		results, _, err := commitDocumentWritesWith(tx, &s.writes.documents, []DocumentCommit{{Write: w, Fact: fact}}, []string{table}, now)
		if err != nil {
			return err
		}
		if err := saveLaunchSetting(tx, stamp, "crew", w.ID, setting, false); err != nil {
			return err
		}
		if _, err := appendBusEventsWith(tx, extra, now); err != nil {
			return err
		}
		result = results[0]
		return nil
	})
	return result, err
}

func (s *Store) LaunchDesktopItems(profileID string) ([]LaunchDesktopItem, error) {
	var items []LaunchDesktopItem
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		all, err := currentLaunchItems(tx)
		for _, item := range all {
			if item.ProfileID == profileID {
				items = append(items, item)
			}
		}
		return err
	})
	return items, err
}

const removableUnnamedDesktop = `tree_json = '' ` +
	`AND name = '' ` +
	`AND id != (SELECT current_desktop_id FROM profiles WHERE id = desktops.profile_id) ` +
	`AND NOT EXISTS (SELECT 1 FROM profile_migration WHERE phase = 'placement_required') ` +
	`AND NOT EXISTS (SELECT 1 FROM launch_desktops WHERE desktop_id = desktops.id)`

const removableDesktop = `tree_json = '' ` +
	`AND id != (SELECT current_desktop_id FROM profiles WHERE id = desktops.profile_id) ` +
	`AND NOT EXISTS (SELECT 1 FROM profile_migration WHERE phase = 'placement_required') ` +
	`AND (` +
	`(name = '' AND NOT EXISTS (SELECT 1 FROM launch_desktops WHERE desktop_id = desktops.id)) ` +
	`OR ephemeral != 0` +
	`)`

func removableDesktopCondition(tx *sql.Tx) (string, error) {
	hasEphemeral, err := columnExists(tx, "desktops", "ephemeral")
	if err != nil {
		return "", err
	}
	if !hasEphemeral {
		return removableUnnamedDesktop, nil
	}
	hasKind, err := columnExists(tx, "desktops", "kind")
	if err != nil || !hasKind {
		return removableDesktop, err
	}
	return removableDesktop + ` AND kind = 'desktop'`, nil
}

// stampEmptyDesktops records when each removable desktop (unnamed and untied, or an ephemeral own
// launch desktop) became empty and not current; true when one just did. It reads first so a
// read-only profiles transaction never takes SQLite's write lock.
func stampEmptyDesktops(tx *sql.Tx, now string) (bool, error) {
	removable, err := removableDesktopCondition(tx)
	if err != nil {
		return false, err
	}
	var stale bool
	if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM desktops WHERE (empty_since = '') = (` + removable + `))`).Scan(&stale); err != nil || !stale {
		return false, err
	}
	if _, err := tx.Exec(`UPDATE desktops SET empty_since = '' WHERE empty_since != '' AND NOT (` + removable + `)`); err != nil {
		return false, err
	}
	stamped, err := tx.Exec(`UPDATE desktops SET empty_since = ? WHERE empty_since = '' AND `+removable, now)
	if err != nil {
		return false, err
	}
	count, err := stamped.RowsAffected()
	return count > 0, err
}

// OnEmptyDesktop tells fn when a removable desktop just became empty and not current.
func (s *Store) OnEmptyDesktop(fn func(emptiedAt time.Time)) {
	s.emptyDesktop = fn
}

// TerminalBinding survives placement changes until its session closes.
type TerminalBinding struct {
	TerminalID protocol.TerminalID
	SessionID  protocol.SessionID
	Copied     bool
	AskID      string
	MoveCheck  string
	ChatSignIn protocol.ChatSignInPlace
}

// OnTerminalBindings hands fn every binding after each commit that can change them, under the store
// lock, so the registry it feeds never sees two commits out of order.
func (s *Store) OnTerminalBindings(fn func([]TerminalBinding)) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.terminalBindings = fn
	s.announceTerminalBindingsLocked()
}

func (s *Store) announceTerminalBindingsLocked() {
	if s.terminalBindings == nil || s.db == nil {
		return
	}
	rows, err := s.db.Query(`SELECT b.terminal_id, b.session_id, COALESCE(s.copied_from, '') != '', COALESCE(b.ask_id, ''), COALESCE(b.move_check, ''), COALESCE(b.chat_sign_in_agent, ''), COALESCE(b.chat_sign_in_provider, '') FROM terminal_bindings b
 LEFT JOIN sessions s ON s.id = b.session_id
 LEFT JOIN desktop_panes p ON p.runtime_id = b.terminal_id
 ORDER BY COALESCE(p.created_at, ''), COALESCE(p.pane_id, ''), b.terminal_id`)
	if err != nil {
		log.Printf("[store] listing terminal bindings: %v", err)
		return
	}
	defer rows.Close()
	var bindings []TerminalBinding
	for rows.Next() {
		var binding TerminalBinding
		if err := rows.Scan(&binding.TerminalID, &binding.SessionID, &binding.Copied, &binding.AskID, &binding.MoveCheck, &binding.ChatSignIn.Agent, &binding.ChatSignIn.Provider); err != nil {
			log.Printf("[store] listing terminal bindings: %v", err)
			return
		}
		bindings = append(bindings, binding)
	}
	if err := rows.Err(); err != nil {
		log.Printf("[store] listing terminal bindings: %v", err)
		return
	}
	s.terminalBindings(bindings)
}

func (s *Store) announceEmptyDesktop(emptiedAt time.Time) {
	if s.emptyDesktop != nil {
		s.emptyDesktop(emptiedAt)
	}
}

// RemoveEmptyDesktops deletes removable desktops empty and not current for at least grace. It names their
// profiles and when the next remaining one is due, zero when none is.
func (s *Store) RemoveEmptyDesktops(grace time.Duration) ([]string, time.Time, error) {
	var profileIDs []string
	var next time.Time
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		if _, err := stampEmptyDesktops(tx, now); err != nil {
			return err
		}
		at, err := time.Parse(sortableTimeFormat, now)
		if err != nil {
			return err
		}
		const due = `empty_since != '' AND empty_since <= ?`
		cutoff := at.Add(-grace).Format(sortableTimeFormat)
		if profileIDs, err = queryColumn[string](tx, `SELECT DISTINCT profile_id FROM desktops WHERE `+due, cutoff); err != nil {
			return err
		}
		ids, err := queryColumn[string](tx, `SELECT id FROM desktops WHERE `+due, cutoff)
		if err != nil {
			return err
		}
		for _, id := range ids {
			if err := deleteDesktop(tx, id); err != nil {
				return err
			}
		}
		var earliest string
		if err := tx.QueryRow(`SELECT COALESCE(MIN(empty_since), '') FROM desktops WHERE empty_since != ''`).Scan(&earliest); err != nil || earliest == "" {
			return err
		}
		since, err := time.Parse(sortableTimeFormat, earliest)
		next = since.Add(grace)
		return err
	})
	return profileIDs, next, err
}

// appendLaunchDesktopFacts refreshes the items that start on desktopID, whose labels name it.
func appendLaunchDesktopFacts(tx *sql.Tx, desktopID string) error {
	rows, err := tx.Query(`SELECT kind,item_id FROM launch_desktops WHERE desktop_id = ?`, desktopID)
	if err != nil {
		return err
	}
	var items [][2]string
	for rows.Next() {
		var item [2]string
		if err := rows.Scan(&item[0], &item[1]); err != nil {
			rows.Close()
			return err
		}
		items = append(items, item)
	}
	if err := rows.Close(); err != nil {
		return err
	}
	for _, item := range items {
		name := "crew.updated"
		if item[0] == "automation" {
			name = "automation.changed"
		}
		if _, err := appendBusEventWith(tx, BusEvent{Name: name, Subject: item[1]}, time.Now()); err != nil {
			return err
		}
	}
	return nil
}

func bindTerminalTx(tx *sql.Tx, terminal protocol.TerminalID, session protocol.SessionID) error {
	_, err := tx.Exec(`INSERT INTO terminal_bindings (terminal_id, session_id) VALUES (?, ?)
 ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id, ask_id = NULL, move_check = NULL, chat_sign_in_agent = NULL, chat_sign_in_provider = NULL`, terminal, session)
	return err
}

// PlaceInAsk makes the open ask askID the place of session's terminal, with no pane; ErrAskNotOpen when it is not open.
func (s *Store) PlaceInAsk(session protocol.SessionID, terminal protocol.TerminalID, askID string) error {
	return s.profilesTx(func(tx *sql.Tx, _ string) error {
		return expectOpenAsk(tx.Exec(`INSERT INTO terminal_bindings (terminal_id, session_id, ask_id)
 SELECT ?, ?, ? WHERE EXISTS (SELECT 1 FROM asks WHERE id = ? AND `+openAsk+`)
 ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id, ask_id = excluded.ask_id, move_check = NULL, chat_sign_in_agent = NULL, chat_sign_in_provider = NULL`, terminal, session, askID, askID))
	})
}

// PlaceInMoveCheck makes the failed home move check named check the place of session's terminal, with no pane.
func (s *Store) PlaceInMoveCheck(session protocol.SessionID, terminal protocol.TerminalID, check string) error {
	return s.profilesTx(func(tx *sql.Tx, _ string) error {
		_, err := tx.Exec(`INSERT INTO terminal_bindings (terminal_id, session_id, move_check) VALUES (?, ?, ?)
 ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id, ask_id = NULL, move_check = excluded.move_check, chat_sign_in_agent = NULL, chat_sign_in_provider = NULL`, terminal, session, check)
		return err
	})
}

// PlaceInChatSignIn makes the chat sign-in signIn, on session's machine, the place of session's terminal, with no pane.
func (s *Store) PlaceInChatSignIn(session protocol.SessionID, terminal protocol.TerminalID, signIn protocol.ChatSignInPlace) error {
	return s.profilesTx(func(tx *sql.Tx, _ string) error {
		_, err := tx.Exec(`INSERT INTO terminal_bindings (terminal_id, session_id, chat_sign_in_agent, chat_sign_in_provider) VALUES (?, ?, ?, ?)
 ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id, ask_id = NULL, move_check = NULL, chat_sign_in_agent = excluded.chat_sign_in_agent, chat_sign_in_provider = excluded.chat_sign_in_provider`, terminal, session, signIn.Agent, signIn.Provider)
		return err
	})
}

// TerminalsOfMoveChecks lists the terminals that a move check holds on machine host, leaving out the copies an outpost keeps of its home's.
func (s *Store) TerminalsOfMoveChecks(host string) ([]TerminalBinding, error) {
	return s.moveCheckTerminals(` AND s.host = ?`, host)
}

// TerminalsOfAllMoveChecks lists the terminals that a move check holds on any machine, leaving out the copies an outpost keeps of its home's.
func (s *Store) TerminalsOfAllMoveChecks() ([]TerminalBinding, error) {
	return s.moveCheckTerminals(``)
}

func (s *Store) moveCheckTerminals(onHost string, args ...any) ([]TerminalBinding, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil, nil
	}
	rows, err := s.db.Query(`SELECT b.terminal_id, b.session_id, b.move_check FROM terminal_bindings b JOIN sessions s ON s.id = b.session_id
 WHERE b.move_check IS NOT NULL AND COALESCE(s.copied_from, '') = ''`+onHost+` ORDER BY b.terminal_id`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var bindings []TerminalBinding
	for rows.Next() {
		var binding TerminalBinding
		if err := rows.Scan(&binding.TerminalID, &binding.SessionID, &binding.MoveCheck); err != nil {
			return nil, err
		}
		bindings = append(bindings, binding)
	}
	return bindings, rows.Err()
}

// TerminalsOfClosedAsks lists the terminals held by an ask that is no longer open, leaving out the copies an outpost keeps of its home's.
func (s *Store) TerminalsOfClosedAsks() ([]TerminalBinding, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil, nil
	}
	rows, err := s.db.Query(`SELECT b.terminal_id, b.session_id, b.ask_id FROM terminal_bindings b JOIN sessions s ON s.id = b.session_id
 WHERE b.ask_id IS NOT NULL AND COALESCE(s.copied_from, '') = ''
 AND NOT EXISTS (SELECT 1 FROM asks a WHERE a.id = b.ask_id AND a.` + openAsk + `) ORDER BY b.terminal_id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var bindings []TerminalBinding
	for rows.Next() {
		var binding TerminalBinding
		if err := rows.Scan(&binding.TerminalID, &binding.SessionID, &binding.AskID); err != nil {
			return nil, err
		}
		bindings = append(bindings, binding)
	}
	return bindings, rows.Err()
}
