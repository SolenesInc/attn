package store

import (
	"cmp"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"maps"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/rankkey"
	"github.com/victorarias/attn/internal/stepclock"
)

var errNoTerminal = errors.New("no terminal named: a chat pane holds none")

type LeafMove struct {
	Source      profiles.Desktop
	Target      profiles.Desktop
	FinalLeafID string
	Moved       []layouttree.MovedLeaf
}

type LeafMoveRequest struct {
	SourceDesktopID    string
	TargetDesktopID    string
	TargetShortcutSlot int
	UseActiveAnchor    bool
	LeafID             string
	AnchorID           string
	Direction          layouttree.Direction
	Before             bool
	LeafShare          float64
	Activate           bool
	WholeColumn        bool
}

type SessionPlacementRequest struct {
	DesktopID    string
	SessionID    protocol.SessionID
	Kind         profiles.PaneKind
	RuntimeID    protocol.TerminalID
	AnchorPaneID string
	Direction    layouttree.Direction
	NewPaneShare float64
	Title        string
	Status       profiles.PaneStatus
	Focus        bool
	AddsTerminal bool
}

func (r SessionPlacementRequest) anotherTile(paneID, now string) map[string]string {
	if !r.AddsTerminal {
		return nil
	}
	return map[string]string{paneID: now}
}

func firstChildRatio(leafShare float64, leafIsFirst bool) float64 {
	if !(leafShare > 0 && leafShare < 1) {
		return layouttree.DefaultSplitRatio
	}
	if leafIsFirst {
		return leafShare
	}
	return 1 - leafShare
}

func newProfileEntityID(prefix string) string {
	return prefix + "-" + uuid.NewString()
}

func (s *Store) profilesTx(fn func(tx *sql.Tx, now string) error) error {
	_, err := s.profilesTxSeq(fn)
	return err
}

func (s *Store) profilesTxSeq(fn func(tx *sql.Tx, now string) error) (int64, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return 0, profiles.Errorf(profiles.CodeUnavailable, "profiles need the SQLite store")
	}
	s.profilesSeq++
	seq := s.profilesSeq
	tx, err := s.home.db.Begin()
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	at := stepclock.Process().Wall().UTC()
	now := at.Format(sortableTimeFormat)
	if err := fn(tx, now); err != nil {
		return 0, err
	}
	emptied, err := stampEmptyDesktops(tx, now)
	if err != nil {
		return 0, err
	}
	if err := tx.Commit(); err != nil {
		return 0, err
	}
	s.announceTerminalBindingsLocked()
	if emptied {
		s.announceEmptyDesktop(at)
	}
	return seq, nil
}

const profileColumns = `id, name, current_desktop_id, last_used_at, revision, deleted_at, chief_session_id`

func scanProfile(row rowScanner) (profiles.Profile, error) {
	var profile profiles.Profile
	err := row.Scan(&profile.ID, &profile.Name, &profile.CurrentDesktopID, &profile.LastUsedAt, &profile.Revision, &profile.DeletedAt, &profile.ChiefSessionID)
	return profile, err
}

func loadProfile(q rowQuerier, id string) (profiles.Profile, error) {
	profile, err := scanProfile(q.QueryRow(`SELECT `+profileColumns+` FROM profiles WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return profiles.Profile{}, profiles.Errorf(profiles.CodeNotFound, "profile %q does not exist", id)
	}
	return profile, err
}

func loadLiveProfile(q rowQuerier, id string) (profiles.Profile, error) {
	profile, err := loadProfile(q, id)
	if err != nil {
		return profiles.Profile{}, err
	}
	if profile.Deleted() {
		return profiles.Profile{}, profiles.Errorf(profiles.CodeProfileDeleted, "profile %q (%s) was deleted at %s", profile.Name, profile.ID, profile.DeletedAt)
	}
	return profile, nil
}

func requireRevision(entity, id string, expected, current int64) error {
	if expected != current {
		return profiles.Stale(entity, id, expected, current)
	}
	return nil
}

func rowFound(row rowScanner, dest ...any) (bool, error) {
	err := row.Scan(dest...)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	return true, nil
}

func queryColumn[T any](q queryer, query string, args ...any) ([]T, error) {
	rows, err := q.Query(query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []T
	for rows.Next() {
		var value T
		if err := rows.Scan(&value); err != nil {
			return nil, err
		}
		out = append(out, value)
	}
	return out, rows.Err()
}

func ensureLiveProfileNameFree(tx *sql.Tx, name, exceptID string) error {
	var (
		holder     string
		holderName string
	)
	taken, err := rowFound(tx.QueryRow(`SELECT id, name FROM profiles WHERE name = ? COLLATE NOCASE AND deleted_at = '' AND id != ?`, name, exceptID), &holder, &holderName)
	if err != nil {
		return err
	}
	if taken {
		return profiles.Errorf(profiles.CodeNameTaken, "profile name %q is already used by profile %q (%s); names ignore case", name, holderName, holder)
	}
	return nil
}

const desktopColumns = `id, profile_id, name, order_key, tree_json, active_pane_id, focus_history, revision`

func scanDesktopRow(row rowScanner) (profiles.Desktop, error) {
	var desktop profiles.Desktop
	var treeJSON, focusJSON string
	if err := row.Scan(&desktop.ID, &desktop.ProfileID, &desktop.Name, &desktop.OrderKey, &treeJSON, &desktop.ActivePaneID, &focusJSON, &desktop.Revision); err != nil {
		return profiles.Desktop{}, err
	}
	desktop.ShortcutSlot = profiles.DesktopSlot(desktop.ID)
	tree, err := layouttree.DecodeLayout(treeJSON)
	if err != nil {
		return profiles.Desktop{}, profiles.Errorf(profiles.CodeInvalid, "desktop %s has a stored tree that does not decode: %v", desktop.ID, err)
	}
	desktop.Tree = tree
	if err := json.Unmarshal([]byte(focusJSON), &desktop.FocusHistory); err != nil {
		return profiles.Desktop{}, profiles.Errorf(profiles.CodeInvalid, "desktop %s has a stored focus history that does not decode: %v", desktop.ID, err)
	}
	return desktop, nil
}

type queryer interface {
	Query(query string, args ...any) (*sql.Rows, error)
	QueryRow(query string, args ...any) *sql.Row
}

func loadDesktopPanes(q queryer, desktopID string) ([]profiles.Pane, error) {
	rows, err := q.Query(`
		SELECT pane_id, desktop_id, kind, session_id, runtime_id, title, status, error
		FROM desktop_panes WHERE desktop_id = ? ORDER BY created_at, pane_id`, desktopID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var panes []profiles.Pane
	for rows.Next() {
		var pane profiles.Pane
		if err := rows.Scan(&pane.PaneID, &pane.DesktopID, &pane.Kind, &pane.SessionID, &pane.RuntimeID, &pane.Title, &pane.Status, &pane.Error); err != nil {
			return nil, err
		}
		panes = append(panes, pane)
	}
	return panes, rows.Err()
}

func loadDesktop(q queryer, id string) (profiles.Desktop, error) {
	desktop, err := scanDesktopRow(q.QueryRow(`SELECT `+desktopColumns+` FROM desktops WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return profiles.Desktop{}, profiles.Errorf(profiles.CodeNotFound, "desktop %q does not exist", id)
	}
	if err != nil {
		return profiles.Desktop{}, err
	}
	if err := loadDesktopKind(q, &desktop); err != nil {
		return profiles.Desktop{}, err
	}
	if err := loadDesktopNarrowestCols(q, &desktop); err != nil {
		return profiles.Desktop{}, err
	}
	desktop.Panes, err = loadDesktopPanes(q, id)
	return desktop, err
}

func listDesktops(q queryer, profileID string) ([]profiles.Desktop, error) {
	rows, err := q.Query(`SELECT `+desktopColumns+` FROM desktops WHERE profile_id = ? ORDER BY order_key, id`, profileID)
	if err != nil {
		return nil, err
	}
	var desktops []profiles.Desktop
	for rows.Next() {
		desktop, err := scanDesktopRow(rows)
		if err != nil {
			rows.Close()
			return nil, err
		}
		desktops = append(desktops, desktop)
	}
	if err := rows.Close(); err != nil {
		return nil, err
	}
	for i := range desktops {
		if desktops[i].Panes, err = loadDesktopPanes(q, desktops[i].ID); err != nil {
			return nil, err
		}
	}
	return desktops, nil
}

func insertDesktop(tx *sql.Tx, now, profileID, name string, slot int) (profiles.Desktop, error) {
	if err := profiles.ValidateShortcutSlot(slot); err != nil {
		return profiles.Desktop{}, err
	}
	desktops, err := profileDesktops(tx, profileID)
	if err != nil {
		return profiles.Desktop{}, err
	}
	position := len(desktops)
	if slot > 0 {
		position = 0
		if len(desktops) > 0 && desktops[0].Kind == profiles.DesktopKindHome {
			position = 1
		}
		lowerSlot := 0
		for i, desktop := range desktops {
			if desktop.ShortcutSlot > lowerSlot && desktop.ShortcutSlot < slot {
				lowerSlot = desktop.ShortcutSlot
				position = i + 1
			}
		}
	}
	previousKey, nextKey := "", ""
	if position > 0 {
		previousKey = desktops[position-1].OrderKey
	}
	if position < len(desktops) {
		nextKey = desktops[position].OrderKey
	}
	orderKey, err := rankkey.Between(previousKey, nextKey)
	if err != nil {
		return profiles.Desktop{}, err
	}
	if err := ensureShortcutSlotFree(tx, profileID, slot); err != nil {
		return profiles.Desktop{}, err
	}
	desktop := profiles.Desktop{
		ID:           newDesktopID(profileID, slot),
		ProfileID:    profileID,
		Name:         strings.TrimSpace(name),
		ShortcutSlot: slot,
		OrderKey:     orderKey,
		Revision:     1,
	}
	_, err = tx.Exec(`
		INSERT INTO desktops (id, profile_id, name, order_key, tree_json, active_pane_id, revision, created_at, updated_at)
		VALUES (?, ?, ?, ?, '', '', 1, ?, ?)`,
		desktop.ID, profileID, desktop.Name, desktop.OrderKey, now, now)
	return desktop, err
}

func newDesktopID(profileID string, slot int) string {
	if slot == 0 {
		return newProfileEntityID("desktop")
	}
	return profiles.NumberedDesktopID(profileID, slot)
}

func ensureShortcutSlotFree(tx *sql.Tx, profileID string, slot int) error {
	if slot == 0 {
		return nil
	}
	holder := profiles.NumberedDesktopID(profileID, slot)
	taken, err := rowFound(tx.QueryRow(`SELECT 1 FROM desktops WHERE id = ?`, holder), new(int))
	if err != nil {
		return err
	}
	if taken {
		return profiles.Errorf(profiles.CodeSlotTaken, "shortcut slot %d of profile %s is held by desktop %s", slot, profileID, holder)
	}
	return nil
}

func lowestFreeShortcutSlot(tx *sql.Tx, profileID string) (int, error) {
	ids, err := queryColumn[string](tx, `SELECT id FROM desktops WHERE profile_id = ?`, profileID)
	if err != nil {
		return 0, err
	}
	taken := make(map[int]bool, len(ids))
	for _, id := range ids {
		taken[profiles.DesktopSlot(id)] = true
	}
	for slot := profiles.FirstShortcutSlot; slot <= profiles.LastShortcutSlot; slot++ {
		if !taken[slot] {
			return slot, nil
		}
	}
	return 0, nil
}

func bumpProfile(tx *sql.Tx, profile *profiles.Profile) error {
	profile.Revision++
	_, err := tx.Exec(`UPDATE profiles SET name = ?, current_desktop_id = ?, revision = ? WHERE id = ?`,
		profile.Name, profile.CurrentDesktopID, profile.Revision, profile.ID)
	return err
}

func touchProfileUse(tx *sql.Tx, profile *profiles.Profile, now string) error {
	profile.LastUsedAt = now
	_, err := tx.Exec(`UPDATE profiles SET last_used_at = ? WHERE id = ?`, now, profile.ID)
	return err
}

func (s *Store) CreateProfile(name string, createdFact ...string) (profiles.Profile, profiles.Desktop, error) {
	var profile profiles.Profile
	var desktop profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		trimmed, err := profiles.ValidateName("profile", name)
		if err != nil {
			return err
		}
		if err := ensureLiveProfileNameFree(tx, trimmed, ""); err != nil {
			return err
		}
		profile = profiles.Profile{ID: newProfileEntityID("profile"), Name: trimmed, Revision: 1}
		if desktop, err = insertDesktop(tx, now, profile.ID, "", profiles.FirstShortcutSlot); err != nil {
			return err
		}
		if err := insertHomeDesktopMode(tx, now, profile.ID, s.homeModules.Load()); err != nil {
			return err
		}
		profile.CurrentDesktopID = desktop.ID
		if s.homeListed.Load() {
			profile.CurrentDesktopID = profiles.HomeDesktopID(profile.ID)
		}
		if _, err = tx.Exec(`
			INSERT INTO profiles (id, name, current_desktop_id, last_used_at, revision, created_at, deleted_at)
			VALUES (?, ?, ?, '', 1, ?, '')`, profile.ID, profile.Name, profile.CurrentDesktopID, now); err != nil {
			return err
		}
		if fact := firstNonEmpty(createdFact); fact != "" {
			if _, err := appendBusEventWith(tx, BusEvent{Name: fact, Subject: profile.ID}, stepclock.Process().Wall()); err != nil {
				return err
			}
		}
		return nil
	})
	return profile, desktop, err
}

func (s *Store) LiveProfile(id string) (profiles.Profile, error) {
	var profile profiles.Profile
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		var err error
		profile, err = loadLiveProfile(tx, id)
		return err
	})
	return profile, err
}

func (s *Store) GetProfile(id string) (profiles.Profile, error) {
	var profile profiles.Profile
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		var err error
		profile, err = loadProfile(tx, id)
		return err
	})
	return profile, err
}

func (s *Store) ListProfiles(includeDeleted bool) ([]profiles.Profile, error) {
	var out []profiles.Profile
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		query := `SELECT ` + profileColumns + ` FROM profiles`
		if !includeDeleted {
			query += ` WHERE deleted_at = ''`
		}
		rows, err := tx.Query(query + ` ORDER BY created_at, id`)
		if err != nil {
			return err
		}
		defer rows.Close()
		for rows.Next() {
			profile, err := scanProfile(rows)
			if err != nil {
				return err
			}
			out = append(out, profile)
		}
		return rows.Err()
	})
	return out, err
}

func (s *Store) MostRecentlyUsedProfile() (profiles.Profile, error) {
	var profile profiles.Profile
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		var err error
		profile, err = scanProfile(tx.QueryRow(`
			SELECT ` + profileColumns + ` FROM profiles WHERE deleted_at = ''
			ORDER BY last_used_at DESC, created_at, id LIMIT 1`))
		if errors.Is(err, sql.ErrNoRows) {
			return profiles.Errorf(profiles.CodeNotFound, "no profile exists")
		}
		return err
	})
	return profile, err
}

func (s *Store) RenameProfile(id, name string, expectedRevision int64, facts ...BusEvent) (profiles.Profile, error) {
	var profile profiles.Profile
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		trimmed, err := profiles.ValidateName("profile", name)
		if err != nil {
			return err
		}
		if profile, err = loadLiveProfile(tx, id); err != nil {
			return err
		}
		if err := requireRevision("profile", id, expectedRevision, profile.Revision); err != nil {
			return err
		}
		if err := ensureLiveProfileNameFree(tx, trimmed, id); err != nil {
			return err
		}
		profile.Name = trimmed
		if err := bumpProfile(tx, &profile); err != nil {
			return err
		}
		_, err = appendBusEventsWith(tx, facts, stepclock.Process().Wall())
		return err
	})
	return profile, err
}

func (s *Store) SelectProfile(id string) (profiles.Profile, error) {
	var profile profiles.Profile
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		var err error
		if profile, err = loadLiveProfile(tx, id); err != nil {
			return err
		}
		return touchProfileUse(tx, &profile, now)
	})
	return profile, err
}

func (s *Store) ProfileArrangement(id string) (profiles.Profile, []profiles.Desktop, error) {
	profile, desktops, _, err := s.ProfileArrangementSeq(id)
	return profile, desktops, err
}

func (s *Store) ProfileArrangementSeq(id string) (profiles.Profile, []profiles.Desktop, int64, error) {
	var profile profiles.Profile
	var desktops []profiles.Desktop
	seq, err := s.profilesTxSeq(func(tx *sql.Tx, _ string) error {
		var err error
		if profile, err = loadProfile(tx, id); err != nil {
			return err
		}
		if desktops, err = profileDesktops(tx, id); err != nil {
			return err
		}
		desktops = s.listedDesktops(desktops)
		return markEphemeralDesktops(tx, id, desktops)
	})
	return profile, desktops, seq, err
}

func ensureNotLastProfile(tx *sql.Tx, profile profiles.Profile) error {
	var live int
	if err := tx.QueryRow(`SELECT COUNT(*) FROM profiles WHERE deleted_at = ''`).Scan(&live); err != nil {
		return err
	}
	if live <= 1 {
		return profiles.Errorf(profiles.CodeLastProfile, "profile %q (%s) is the last profile and cannot be deleted", profile.Name, profile.ID)
	}
	return nil
}

func deleteProfileDesktops(tx *sql.Tx, profileID string) error {
	if _, err := tx.Exec(`DELETE FROM desktop_panes WHERE desktop_id IN (SELECT id FROM desktops WHERE profile_id = ?)`, profileID); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM launch_desktops WHERE desktop_id IN (SELECT id FROM desktops WHERE profile_id = ?)
		OR (kind = 'crew' AND item_id IN (SELECT member_key FROM crew_members WHERE profile_id = ?))
		OR (kind = 'automation' AND item_id IN (SELECT CAST(id AS TEXT) FROM automation_definitions WHERE profile_id = ?))`, profileID, profileID, profileID); err != nil {
		return err
	}
	_, err := tx.Exec(`DELETE FROM desktops WHERE profile_id = ?`, profileID)
	return err
}

func deleteProfileViews(tx *sql.Tx, profileID string) error {
	for _, statement := range []string{
		`DELETE FROM view_files WHERE profile_id = ?`,
		`DELETE FROM view_versions WHERE profile_id = ?`,
		`DELETE FROM views WHERE profile_id = ?`,
		`DELETE FROM view_started WHERE profile_id = ?`,
		`DELETE FROM view_drafts WHERE profile_id = ?`,
		`DELETE FROM view_sends WHERE profile_id = ?`,
	} {
		if _, err := tx.Exec(statement, profileID); err != nil {
			return err
		}
	}
	return nil
}

var profileOwnedTables = []string{
	"approval_rules",
	"artifacts",
	"attachments",
	"attndoc_sidecar",
	"attndoc_sidecar_ops",
	"automation_continuity_bindings",
	"automation_runs",
	"bots",
	"command_usage",
	"file_activity",
	"model_calls",
	"module_command_runs",
	"notice_runs",
	"notifications",
	"paired_senders",
	"phone_pairings",
	"phone_push_bells",
	"profile_settings",
	"quick_captures",
	"recent_locations",
	"seed_waits",
	"sent_phone_pushes",
	"terminal_views",
	"update_requests",
	"vents",
}

func deleteProfileOwnedRows(tx *sql.Tx, profileID string) error {
	if err := deleteBotVersions(tx, "profile_id", profileID); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM artifact_versions WHERE artifact_id IN (SELECT id FROM artifacts WHERE profile_id = ?)`, profileID); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM delegation_operations
		WHERE profile_id = ?
		   OR session_id IN (SELECT id FROM sessions WHERE profile_id = ?)
		   OR json_extract(request_json, '$.profile_id') = ?
		   OR json_extract(request_json, '$.source_session_id') IN (SELECT id FROM sessions WHERE profile_id = ?)`,
		profileID, profileID, profileID, profileID); err != nil {
		return err
	}
	for _, table := range profileOwnedTables {
		if _, err := tx.Exec(`DELETE FROM `+table+` WHERE profile_id = ?`, profileID); err != nil {
			return err
		}
	}
	return nil
}

func queryStrings(tx *sql.Tx, query string, args ...any) ([]string, error) {
	rows, err := tx.Query(query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var value string
		if err := rows.Scan(&value); err != nil {
			return nil, err
		}
		if value != "" {
			out = append(out, value)
		}
	}
	return out, rows.Err()
}

func jsonStringArray(values []string) (string, error) {
	if len(values) == 0 {
		return "[]", nil
	}
	encoded, err := json.Marshal(values)
	if err != nil {
		return "", err
	}
	return string(encoded), nil
}

func collectProfileSeedIDs(tx *sql.Tx, profileID string) ([]string, error) {
	_, table, found, err := readCollectionTx(tx, garden.Namespace, garden.CollectionSeeds)
	if err != nil || !found {
		return nil, err
	}
	return queryStrings(tx, `SELECT id FROM `+table+` WHERE json_extract(body, '$.profile_id') = ?`, profileID)
}

func deleteProfileAsks(tx *sql.Tx, profileID, ownedAddressesJSON string) ([]string, error) {
	closedAsks, err := deleteAsks(tx,
		`DELETE FROM asks WHERE session_id IN (SELECT id FROM sessions WHERE profile_id = ?)
		 OR address IN (SELECT value FROM json_each(?)) RETURNING id`,
		profileID, ownedAddressesJSON)
	if err != nil {
		return nil, err
	}
	if len(closedAsks) > 0 {
		askIDsJSON, err := jsonStringArray(closedAsks)
		if err != nil {
			return nil, err
		}
		for _, table := range []string{"ask_drafts", "ask_references", "ask_amendments", "ask_command_runs"} {
			if _, err := tx.Exec(`DELETE FROM `+table+` WHERE ask_id IN (SELECT value FROM json_each(?))`, askIDsJSON); err != nil {
				return nil, err
			}
		}
	}
	if _, err := tx.Exec(`DELETE FROM ask_command_runs WHERE session_id IN (SELECT id FROM sessions WHERE profile_id = ?)`, profileID); err != nil {
		return nil, err
	}
	return closedAsks, nil
}

func deleteProfileInbox(tx *sql.Tx, profileID, ownedAddressesJSON string) error {
	if _, err := tx.Exec(`DELETE FROM inbox_items WHERE address IN (SELECT value FROM json_each(?))`, ownedAddressesJSON); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM inbox_delivery WHERE address IN (SELECT value FROM json_each(?))`, ownedAddressesJSON); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM inbox_doorbells WHERE session_id IN (SELECT id FROM sessions WHERE profile_id = ?)`, profileID); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM peer_messages WHERE sender IN (SELECT value FROM json_each(?))`, ownedAddressesJSON); err != nil {
		return err
	}
	return nil
}

func deleteProfileWatchesAndGardenMeta(tx *sql.Tx, profileID, seedIDsJSON, runIDsJSON, ownedAddressesJSON string) error {
	if _, err := tx.Exec(
		`DELETE FROM pull_request_watches WHERE session_id IN (SELECT id FROM sessions WHERE profile_id = ?)
		 OR address IN (SELECT value FROM json_each(?))`,
		profileID, ownedAddressesJSON); err != nil {
		return err
	}
	if _, err := tx.Exec(
		`DELETE FROM garden_seed_watches WHERE watcher IN (SELECT value FROM json_each(?))
		 OR seed_id IN (SELECT value FROM json_each(?))`,
		ownedAddressesJSON, seedIDsJSON); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM garden_seed_artifact_observations WHERE seed_id IN (SELECT value FROM json_each(?))`, seedIDsJSON); err != nil {
		return err
	}
	if _, err := tx.Exec(
		`DELETE FROM garden_seed_event_sources
		 WHERE (source_kind = 'seed' AND source_id IN (SELECT value FROM json_each(?)))
		 OR (source_kind = 'automation_run' AND source_id IN (SELECT value FROM json_each(?)))`,
		seedIDsJSON, runIDsJSON); err != nil {
		return err
	}
	return nil
}

func deleteProfileAutomations(tx *sql.Tx, profileID string) error {
	for _, stmt := range []string{
		`DELETE FROM automation_runs WHERE profile_id = ? OR definition_id IN (SELECT id FROM automation_definitions WHERE profile_id = ?)`,
		`DELETE FROM automation_continuity_bindings WHERE profile_id = ? OR definition_id IN (SELECT id FROM automation_definitions WHERE profile_id = ?)`,
	} {
		if _, err := tx.Exec(stmt, profileID, profileID); err != nil {
			return err
		}
	}
	for _, table := range automationDefinitionTables {
		if _, err := tx.Exec(`DELETE FROM `+table+` WHERE definition_id IN (SELECT id FROM automation_definitions WHERE profile_id = ?)`, profileID); err != nil {
			return err
		}
	}
	_, err := tx.Exec(`DELETE FROM automation_definitions WHERE profile_id = ?`, profileID)
	return err
}

func deleteProfileSessionAux(tx *sql.Tx, profileID string) error {
	for _, table := range []string{
		"session_annotation_drafts",
		"session_exit_screens",
		"session_focus",
		"session_launches",
		"session_pull_requests",
		"session_routings",
		"session_teardown_tombstones",
		"terminal_bindings",
		"kept_conversation_pins",
		"code_nav_setups",
	} {
		if _, err := tx.Exec(`DELETE FROM `+table+` WHERE session_id IN (SELECT id FROM sessions WHERE profile_id = ?)`, profileID); err != nil {
			return err
		}
	}
	if _, err := tx.Exec(`DELETE FROM terminal_open_commands WHERE opener_session_id IN (SELECT id FROM sessions WHERE profile_id = ?)`, profileID); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM held_phone_pushes WHERE subject = ? OR subject IN (SELECT id FROM sessions WHERE profile_id = ?)`, profileID, profileID); err != nil {
		return err
	}
	if _, err := tx.Exec(
		`DELETE FROM jobs
		 WHERE (kind IN ('session_title', 'session_activity') AND (unique_key IN (SELECT id FROM sessions WHERE profile_id = ?) OR json_extract(payload, '$.session_id') IN (SELECT id FROM sessions WHERE profile_id = ?)))
		 OR (kind = 'conversation_keep' AND unique_key = ?)`,
		profileID, profileID, profileID); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM tasks WHERE subject IN (SELECT id FROM sessions WHERE profile_id = ?)`, profileID); err != nil {
		return err
	}
	return nil
}

func deleteCollectionRowsMatching(tx *sql.Tx, table string, hasText bool, where string, args ...any) (bool, error) {
	if hasText {
		if _, err := tx.Exec(`DELETE FROM `+table+`_text WHERE id IN (SELECT id FROM `+table+` WHERE `+where+`)`, args...); err != nil {
			return false, err
		}
	}
	res, err := tx.Exec(`DELETE FROM `+table+` WHERE `+where, args...)
	if err != nil {
		return false, err
	}
	n, err := res.RowsAffected()
	return n > 0, err
}

func deleteProfileDocuments(tx *sql.Tx, profileID, seedIDsJSON string) ([]string, error) {
	type collectionRow struct {
		id         int64
		namespace  string
		collection string
		textJSON   string
	}
	rows, err := tx.Query(`SELECT id, namespace, collection, text_json FROM document_collections`)
	if err != nil {
		return nil, err
	}
	var collections []collectionRow
	for rows.Next() {
		var row collectionRow
		if err := rows.Scan(&row.id, &row.namespace, &row.collection, &row.textJSON); err != nil {
			rows.Close()
			return nil, err
		}
		collections = append(collections, row)
	}
	if err := rows.Err(); err != nil {
		rows.Close()
		return nil, err
	}
	rows.Close()

	var touched []string
	viewPrefix := "views/" + profileID
	for _, col := range collections {
		table := docstore.TableName(col.id)
		var textFields []string
		_ = json.Unmarshal([]byte(col.textJSON), &textFields)
		hasText := len(textFields) > 0
		if col.namespace == viewPrefix || strings.HasPrefix(col.namespace, viewPrefix+"/") {
			if hasText {
				if _, err := tx.Exec(`DROP TABLE IF EXISTS ` + table + `_text`); err != nil {
					return nil, err
				}
			}
			if _, err := tx.Exec(`DROP TABLE IF EXISTS ` + table); err != nil {
				return nil, err
			}
			if _, err := tx.Exec(`DELETE FROM document_collections WHERE id = ?`, col.id); err != nil {
				return nil, err
			}
			touched = append(touched, table)
			continue
		}

		var changed bool
		switch {
		case col.namespace == garden.Namespace && col.collection == garden.CollectionSeedBodies:
			changed, err = deleteCollectionRowsMatching(tx, table, hasText, `id IN (SELECT value FROM json_each(?))`, seedIDsJSON)
		case col.namespace == garden.Namespace && (col.collection == garden.CollectionNotes || col.collection == garden.CollectionBodyVersions):
			changed, err = deleteCollectionRowsMatching(tx, table, hasText, `json_extract(body, '$.seed') IN (SELECT value FROM json_each(?))`, seedIDsJSON)
		case col.namespace == garden.Namespace && col.collection == garden.CollectionDispatches:
			changed, err = deleteCollectionRowsMatching(tx, table, hasText,
				`json_extract(body, '$.crown') IN (SELECT value FROM json_each(?)) OR json_extract(body, '$.session_id') IN (SELECT id FROM sessions WHERE profile_id = ?)`,
				seedIDsJSON, profileID)
		case col.namespace == crew.Namespace && col.collection == crew.CollectionMembers:
			changed, err = deleteCollectionRowsMatching(tx, table, hasText,
				`id IN (SELECT member_key FROM crew_members WHERE profile_id = ?) OR json_extract(body, '$.profile_id') = ?`,
				profileID, profileID)
		default:
			changed, err = deleteCollectionRowsMatching(tx, table, hasText, `json_extract(body, '$.profile_id') = ?`, profileID)
		}
		if err != nil {
			return nil, err
		}
		if changed {
			touched = append(touched, table)
		}
	}
	return touched, nil
}

func (s *Store) ProfileSessionIDs(profileID string) ([]protocol.SessionID, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`SELECT id FROM sessions WHERE profile_id = ?`, profileID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var ids []protocol.SessionID
	for rows.Next() {
		var id protocol.SessionID
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		ids = append(ids, id)
	}
	return ids, rows.Err()
}

type DeleteProfileFacts struct {
	AskClosed      string
	PhonesChanged  string
	ProfileDeleted string
}

func (s *Store) DeleteProfile(id string, expectedRevision int64, members int, facts ...DeleteProfileFacts) (profiles.Profile, []string, error) {
	var profile profiles.Profile
	var closedAsks []string
	var touchedDocTables []string
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		var err error
		if profile, err = loadLiveProfile(tx, id); err != nil {
			return err
		}
		if err := requireRevision("profile", id, expectedRevision, profile.Revision); err != nil {
			return err
		}
		if err := ensureNotLastProfile(tx, profile); err != nil {
			return err
		}
		if err := ensureNoPendingMigration(tx, profile); err != nil {
			return err
		}
		var sessions, automations, tiles int
		if err := tx.QueryRow(`SELECT count(*) FROM sessions WHERE profile_id = ? AND closed_at = ''`, id).Scan(&sessions); err != nil {
			return err
		}
		if err := tx.QueryRow(`SELECT count(*) FROM automation_definitions WHERE profile_id = ? AND deleted_at = ''`, id).Scan(&automations); err != nil {
			return err
		}
		desktops, err := profileDesktops(tx, id)
		if err != nil {
			return err
		}
		for _, desktop := range ordinaryDesktops(desktops) {
			tiles += len(layouttree.TileIDs(desktop.Tree))
		}

		seeds, err := countOpenProfileSeeds(tx, id)
		if err != nil {
			return err
		}
		pending, err := countPendingProfileDelegations(tx, id)
		if err != nil {
			return err
		}
		if sessions != 0 || members != 0 || automations != 0 || tiles != 0 || seeds != 0 || pending != 0 {
			return fmt.Errorf("profile %q is not empty: %d live agents, %d crew members, %d automations, %d tiles, %d open seeds and %d pending delegations; clean up the profile yourself or ask your agent before deleting it", profile.Name, sessions, members, automations, tiles, seeds, pending)
		}

		sessionIDs, err := queryStrings(tx, `SELECT id FROM sessions WHERE profile_id = ?`, id)
		if err != nil {
			return err
		}
		memberKeys, err := queryStrings(tx, `SELECT member_key FROM crew_members WHERE profile_id = ?`, id)
		if err != nil {
			return err
		}
		seedIDs, err := collectProfileSeedIDs(tx, id)
		if err != nil {
			return err
		}
		runIDs, err := queryStrings(tx, `SELECT id FROM automation_runs WHERE profile_id = ? OR definition_id IN (SELECT id FROM automation_definitions WHERE profile_id = ?)`, id, id)
		if err != nil {
			return err
		}

		ownedAddresses := make([]string, 0, len(sessionIDs)+len(memberKeys)+len(seedIDs)+1)
		ownedAddresses = append(ownedAddresses, "profile:"+id)
		for _, sid := range sessionIDs {
			ownedAddresses = append(ownedAddresses, "session:"+sid)
		}
		for _, key := range memberKeys {
			ownedAddresses = append(ownedAddresses, "member:"+key)
		}
		for _, seedID := range seedIDs {
			ownedAddresses = append(ownedAddresses, "seed:"+seedID)
		}
		ownedAddressesJSON, err := jsonStringArray(ownedAddresses)
		if err != nil {
			return err
		}
		seedIDsJSON, err := jsonStringArray(seedIDs)
		if err != nil {
			return err
		}
		runIDsJSON, err := jsonStringArray(runIDs)
		if err != nil {
			return err
		}

		if err := deleteProfileDesktops(tx, id); err != nil {
			return err
		}
		if err := deleteProfileViews(tx, id); err != nil {
			return err
		}
		if closedAsks, err = deleteProfileAsks(tx, id, ownedAddressesJSON); err != nil {
			return err
		}
		if err := deleteProfileInbox(tx, id, ownedAddressesJSON); err != nil {
			return err
		}
		if err := deleteProfileWatchesAndGardenMeta(tx, id, seedIDsJSON, runIDsJSON, ownedAddressesJSON); err != nil {
			return err
		}
		if err := deleteProfileAutomations(tx, id); err != nil {
			return err
		}
		if err := deleteProfileSessionAux(tx, id); err != nil {
			return err
		}
		if err := deleteProfileOwnedRows(tx, id); err != nil {
			return err
		}
		if touchedDocTables, err = deleteProfileDocuments(tx, id, seedIDsJSON); err != nil {
			return err
		}
		if _, err := tx.Exec(`UPDATE crew_members SET retired_at = CASE WHEN retired_at = '' THEN ? ELSE retired_at END, latest_session = '' WHERE profile_id = ?`, now, id); err != nil {
			return err
		}
		profile.CurrentDesktopID = ""
		profile.ChiefSessionID = ""
		profile.DeletedAt = now
		profile.Revision++
		if _, err = tx.Exec(`UPDATE profiles SET current_desktop_id = '', chief_session_id = '', deleted_at = ?, revision = ? WHERE id = ?`, now, profile.Revision, id); err != nil {
			return err
		}
		if len(facts) > 0 {
			nowAt := stepclock.Process().Wall()
			f := facts[0]
			if err := appendFactsForIDs(tx, f.AskClosed, closedAsks, nowAt); err != nil {
				return err
			}
			var trailing []BusEvent
			if f.PhonesChanged != "" {
				trailing = append(trailing, BusEvent{Name: f.PhonesChanged, Subject: id})
			}
			if f.ProfileDeleted != "" {
				trailing = append(trailing, BusEvent{Name: f.ProfileDeleted, Subject: id})
			}
			if _, err := appendBusEventsWith(tx, trailing, nowAt); err != nil {
				return err
			}
		}
		return nil
	})
	if err != nil {
		return profile, nil, err
	}
	for _, table := range touchedDocTables {
		s.home.writes.documents.reset(table)
	}
	return profile, closedAsks, nil
}

func (s *Store) ProfileChiefs() (map[string]protocol.SessionID, error) {
	chiefs := map[string]protocol.SessionID{}
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		rows, err := tx.Query(`SELECT id, chief_session_id FROM profiles WHERE deleted_at = '' AND chief_session_id != ''`)
		if err != nil {
			return err
		}
		defer rows.Close()
		for rows.Next() {
			var (
				profileID string
				sessionID protocol.SessionID
			)
			if err := rows.Scan(&profileID, &sessionID); err != nil {
				return err
			}
			chiefs[profileID] = sessionID
		}
		return rows.Err()
	})
	return chiefs, err
}

func (s *Store) OldestProfile() (profiles.Profile, error) {
	var profile profiles.Profile
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		var err error
		profile, err = scanProfile(tx.QueryRow(`SELECT ` + profileColumns + ` FROM profiles WHERE deleted_at = '' ORDER BY created_at, id LIMIT 1`))
		if errors.Is(err, sql.ErrNoRows) {
			return profiles.Errorf(profiles.CodeNotFound, "no live profile exists")
		}
		return err
	})
	return profile, err
}

func (s *Store) CreateDesktop(profileID, name string, shortcutSlot int, takeFreeSlot bool) (profiles.Profile, profiles.Desktop, error) {
	var profile profiles.Profile
	var desktop profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		var err error
		if profile, err = loadLiveProfile(tx, profileID); err != nil {
			return err
		}
		if shortcutSlot == 0 && takeFreeSlot {
			if shortcutSlot, err = lowestFreeShortcutSlot(tx, profileID); err != nil {
				return err
			}
		}
		if desktop, err = insertDesktop(tx, now, profileID, name, shortcutSlot); err != nil {
			return err
		}
		profile.CurrentDesktopID = desktop.ID
		return bumpProfile(tx, &profile)
	})
	return profile, desktop, err
}

func (s *Store) GetDesktop(id string) (profiles.Desktop, error) {
	var desktop profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		var err error
		if desktop, err = loadDesktop(tx, id); err != nil {
			return err
		}
		return loadDesktopEphemeral(tx, &desktop)
	})
	return desktop, err
}

func saveDesktop(tx *sql.Tx, now string, desktop *profiles.Desktop) error {
	treeJSON := ""
	if !layouttree.LayoutEmpty(desktop.Tree) {
		encoded, err := layouttree.EncodeLayout(desktop.Tree)
		if err != nil {
			return err
		}
		treeJSON = encoded
	}
	focusJSON, err := json.Marshal(desktop.FocusHistory)
	if err != nil {
		return err
	}
	desktop.Revision++
	_, err = tx.Exec(`
		UPDATE desktops SET name = ?, order_key = ?, tree_json = ?, active_pane_id = ?, focus_history = ?, revision = ?, updated_at = ?
		WHERE id = ?`,
		desktop.Name, desktop.OrderKey, treeJSON, desktop.ActivePaneID, string(focusJSON), desktop.Revision, now, desktop.ID)
	return err
}

func (s *Store) editDesktopRow(id string, edit func(tx *sql.Tx, desktop *profiles.Desktop) error) (profiles.Desktop, error) {
	var desktop profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		var err error
		if desktop, err = loadDesktop(tx, id); err != nil {
			return err
		}
		if err := loadDesktopEphemeral(tx, &desktop); err != nil {
			return err
		}
		if err := edit(tx, &desktop); err != nil {
			return err
		}
		return saveDesktop(tx, now, &desktop)
	})
	return desktop, err
}

func (s *Store) RenameDesktop(id, name string) (profiles.Desktop, error) {
	return s.editDesktopRow(id, func(tx *sql.Tx, desktop *profiles.Desktop) error {
		if err := refuseHomeDesktop(*desktop, "Home cannot be renamed"); err != nil {
			return err
		}
		trimmed := strings.TrimSpace(name)
		if desktop.Name == trimmed && !desktop.Ephemeral {
			return nil
		}
		desktop.Name = trimmed
		desktop.Ephemeral = false
		if _, err := tx.Exec(`UPDATE desktops SET ephemeral = 0 WHERE id = ?`, desktop.ID); err != nil {
			return err
		}
		return appendLaunchDesktopFacts(tx, desktop.ID)
	})
}

func (s *Store) ReorderDesktop(id, previousID, nextID string) (profiles.Desktop, error) {
	return s.editDesktopRow(id, func(tx *sql.Tx, desktop *profiles.Desktop) error {
		neighbourKey := func(neighbourID string) (string, error) {
			if neighbourID == "" {
				return "", nil
			}
			if neighbourID == id {
				return "", profiles.Errorf(profiles.CodeInvalid, "desktop %s cannot be ordered against itself", id)
			}
			neighbour, err := loadDesktop(tx, neighbourID)
			if err != nil {
				return "", err
			}
			if neighbour.ProfileID != desktop.ProfileID {
				return "", profiles.Errorf(profiles.CodeCrossProfile, "desktop %s belongs to profile %s, not %s", neighbourID, neighbour.ProfileID, desktop.ProfileID)
			}
			return neighbour.OrderKey, nil
		}
		previousKey, err := neighbourKey(previousID)
		if err != nil {
			return err
		}
		nextKey, err := neighbourKey(nextID)
		if err != nil {
			return err
		}
		key, err := rankkey.Between(previousKey, nextKey)
		if err != nil {
			return profiles.Errorf(profiles.CodeInvalid, "desktop %s cannot be ordered between %q and %q: %v", id, previousID, nextID, err)
		}
		desktop.OrderKey = key
		return nil
	})
}

func (s *Store) SetDesktopOrder(profileID string, ids []string) ([]profiles.Desktop, error) {
	var ordered []profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		if _, err := loadLiveProfile(tx, profileID); err != nil {
			return err
		}
		desktops, err := profileDesktops(tx, profileID)
		if err != nil {
			return err
		}
		desktops = s.listedDesktops(desktops)
		if err := markEphemeralDesktops(tx, profileID, desktops); err != nil {
			return err
		}
		remaining := make(map[string]profiles.Desktop, len(desktops))
		for _, desktop := range desktops {
			remaining[desktop.ID] = desktop
		}
		if len(ids) != len(desktops) {
			return profiles.Errorf(profiles.CodeInvalid, "desktop order for profile %s requires all %d desktops exactly once, received %d", profileID, len(desktops), len(ids))
		}
		for _, id := range ids {
			desktop, found := remaining[id]
			if !found {
				return profiles.Errorf(profiles.CodeInvalid, "desktop order for profile %s contains unknown or repeated desktop %s", profileID, id)
			}
			ordered = append(ordered, desktop)
			delete(remaining, id)
		}
		keys := rankkey.Seed(len(ordered))
		for i := range ordered {
			ordered[i].OrderKey = keys[i]
			if err := saveDesktop(tx, now, &ordered[i]); err != nil {
				return err
			}
		}
		return nil
	})
	return ordered, err
}

func (s *Store) CloseDesktop(id string, expectedRevision int64) (profiles.Profile, error) {
	var profile profiles.Profile
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		desktop, err := loadDesktop(tx, id)
		if err != nil {
			return err
		}
		if err := requireRevision("desktop", id, expectedRevision, desktop.Revision); err != nil {
			return err
		}
		if err := refuseHomeDesktop(desktop, "Home cannot be closed; close its tiles instead"); err != nil {
			return err
		}
		profile, err = loadLiveProfile(tx, desktop.ProfileID)
		if err != nil {
			return err
		}
		desktops, err := profileDesktops(tx, profile.ID)
		if err != nil {
			return err
		}
		desktops = s.listedDesktops(desktops)
		if len(desktops) == 1 {
			return profiles.Errorf(profiles.CodeLastDesktop, "Cannot close the only desktop in profile %s", profile.Name)
		}
		for i, candidate := range desktops {
			if candidate.ID == id && profile.CurrentDesktopID == id {
				neighbour := i - 1
				if i == 0 {
					neighbour = 1
				}
				profile.CurrentDesktopID = desktops[neighbour].ID
			}
		}
		if err := appendLaunchDesktopFacts(tx, id); err != nil {
			return err
		}
		if err := deleteDesktop(tx, id); err != nil {
			return err
		}
		return bumpProfile(tx, &profile)
	})
	return profile, err
}

func deleteDesktop(tx *sql.Tx, id string) error {
	if _, err := tx.Exec(`DELETE FROM desktop_panes WHERE desktop_id = ?`, id); err != nil {
		return err
	}
	_, err := tx.Exec(`DELETE FROM desktops WHERE id = ?`, id)
	return err
}

func (s *Store) SetCurrentDesktop(profileID, desktopID string) (profiles.Profile, error) {
	var profile profiles.Profile
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		var err error
		if profile, err = loadLiveProfile(tx, profileID); err != nil {
			return err
		}
		desktop, err := loadDesktop(tx, desktopID)
		if err != nil {
			return err
		}
		if desktop.ProfileID != profileID {
			return profiles.Errorf(profiles.CodeCrossProfile, "desktop %s belongs to profile %s, not %s", desktopID, desktop.ProfileID, profileID)
		}
		if s.unlistedHome(desktop) {
			return profiles.Errorf(profiles.CodeInvalid, "%s", homeUnlisted)
		}
		profile.CurrentDesktopID = desktopID
		profile.LastUsedAt = now
		_, err = tx.Exec(`UPDATE profiles SET current_desktop_id = ?, last_used_at = ? WHERE id = ?`, desktopID, now, profileID)
		return err
	})
	return profile, err
}

func (s *Store) SetActivePane(desktopID, paneID string) (profiles.Profile, profiles.Desktop, error) {
	var profile profiles.Profile
	var desktop profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		var err error
		if desktop, err = loadDesktop(tx, desktopID); err != nil {
			return err
		}
		if !layouttree.HasLeaf(desktop.Tree, paneID) {
			return profiles.Errorf(profiles.CodeNotFound, "leaf %q does not belong to desktop %s", paneID, desktopID)
		}
		if profile, err = loadLiveProfile(tx, desktop.ProfileID); err != nil {
			return err
		}
		if err := saveDesktopFocus(tx, now, &desktop, paneID); err != nil {
			return err
		}
		return touchProfileUse(tx, &profile, now)
	})
	return profile, desktop, err
}

func saveDesktopFocus(tx *sql.Tx, now string, desktop *profiles.Desktop, leafID string) error {
	*desktop = profiles.Focus(profiles.Focus(*desktop, desktop.ActivePaneID), leafID)
	focusJSON, err := json.Marshal(desktop.FocusHistory)
	if err != nil {
		return err
	}
	_, err = tx.Exec(`UPDATE desktops SET active_pane_id = ?, focus_history = ?, updated_at = ? WHERE id = ?`, leafID, string(focusJSON), now, desktop.ID)
	return err
}

func showDesktopLeaf(tx *sql.Tx, now string, profile *profiles.Profile, desktop *profiles.Desktop, leafID string) error {
	if !layouttree.HasLeaf(desktop.Tree, leafID) {
		return profiles.Errorf(profiles.CodeNotFound, "leaf %q does not belong to desktop %s", leafID, desktop.ID)
	}
	if err := saveDesktopFocus(tx, now, desktop, leafID); err != nil {
		return err
	}
	if layouttree.Popped(desktop.Tree, leafID) {
		return touchProfileUse(tx, profile, now)
	}
	profile.CurrentDesktopID = desktop.ID
	profile.LastUsedAt = now
	_, err := tx.Exec(`UPDATE profiles SET current_desktop_id = ?, last_used_at = ? WHERE id = ?`, desktop.ID, now, profile.ID)
	return err
}

func (s *Store) ShowLeaf(desktopID, leafID string) (profiles.Profile, profiles.Desktop, string, error) {
	desktopID, leafID = strings.TrimSpace(desktopID), strings.TrimSpace(leafID)
	var profile profiles.Profile
	var desktop profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		if desktopID == "" || leafID == "" {
			return profiles.Errorf(profiles.CodeInvalid, "showing a leaf needs desktop_id and leaf_id")
		}
		var err error
		if desktop, err = loadDesktop(tx, desktopID); err != nil {
			return err
		}
		if s.unlistedHome(desktop) {
			return profiles.Errorf(profiles.CodeInvalid, "%s", homeUnlisted)
		}
		if profile, err = loadLiveProfile(tx, desktop.ProfileID); err != nil {
			return err
		}
		return showDesktopLeaf(tx, now, &profile, &desktop, leafID)
	})
	return profile, desktop, leafID, err
}

func (s *Store) ShowSession(sessionID protocol.SessionID) (profiles.Profile, profiles.Desktop, string, error) {
	sessionID = protocol.TrimID(sessionID)
	var profile profiles.Profile
	var desktop profiles.Desktop
	var leafID string
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		if sessionID == "" {
			return profiles.Errorf(profiles.CodeInvalid, "showing a session needs session_id")
		}
		profileID, err := openSessionProfileID(tx, sessionID)
		if err != nil {
			return err
		}
		if profileID == "" {
			return profiles.Errorf(profiles.CodeNotFound, "session %s belongs to no profile yet", sessionID)
		}
		if profile, err = loadLiveProfile(tx, profileID); err != nil {
			return err
		}
		tiles, err := sessionTiles(tx, sessionID)
		if err != nil {
			return err
		}
		if len(tiles) > 0 {
			if desktop, leafID, err = shownSessionTile(tx, tiles); err != nil {
				return err
			}
			return showDesktopLeaf(tx, now, &profile, &desktop, leafID)
		}
		if desktop, leafID, err = placeShownSession(tx, now, profile, sessionID); err != nil {
			return err
		}
		return showDesktopLeaf(tx, now, &profile, &desktop, leafID)
	})
	return profile, desktop, leafID, err
}

func shownSessionTile(tx *sql.Tx, tiles []sessionTile) (profiles.Desktop, string, error) {
	var first profiles.Desktop
	for i, tile := range tiles {
		desktop, err := loadDesktop(tx, tile.desktopID)
		if err != nil {
			return profiles.Desktop{}, "", err
		}
		if layouttree.Popped(desktop.Tree, tile.tileID) {
			return desktop, tile.tileID, nil
		}
		if i == 0 {
			first = desktop
		}
	}
	return first, tiles[0].tileID, nil
}

func placeShownSession(tx *sql.Tx, now string, profile profiles.Profile, sessionID protocol.SessionID) (profiles.Desktop, string, error) {
	title, err := sessionLabelTx(tx, sessionID)
	if err != nil {
		return profiles.Desktop{}, "", err
	}
	target, anchor, err := shownSessionPlace(tx, profile, sessionID)
	if err != nil {
		return profiles.Desktop{}, "", err
	}
	paneID := newProfileEntityID("pane")
	desktop, err := placeSessionInTree(tx, target, SessionPlacementRequest{
		SessionID:    sessionID,
		AnchorPaneID: anchor,
		Title:        title,
		Status:       profiles.PaneStatusReady,
		Focus:        true,
	}, paneID)
	if err != nil {
		return profiles.Desktop{}, "", err
	}
	return desktop, paneID, writeCurrentDesktopArrangement(tx, now, &desktop)
}

func shownSessionPlace(tx *sql.Tx, profile profiles.Profile, sessionID protocol.SessionID) (profiles.Desktop, string, error) {
	var asker protocol.SessionID
	held, err := rowFound(tx.QueryRow(`SELECT a.session_id FROM terminal_bindings b JOIN asks a ON a.id = b.ask_id
 WHERE b.session_id = ? ORDER BY b.terminal_id LIMIT 1`, sessionID), &asker)
	if err != nil {
		return profiles.Desktop{}, "", err
	}
	if held {
		tiles, err := sessionTiles(tx, asker)
		if err != nil {
			return profiles.Desktop{}, "", err
		}
		if len(tiles) > 0 {
			desktop, err := loadDesktop(tx, tiles[0].desktopID)
			return desktop, tiles[0].tileID, err
		}
	}
	desktop, err := loadLaunchDesktop(tx, profile, "")
	return desktop, "", err
}

func panePersisted(tx *sql.Tx, desktopID string, pane profiles.Pane) (bool, error) {
	var count int
	if err := tx.QueryRow(`SELECT count(*) FROM desktop_panes WHERE pane_id = ? AND session_id = ? AND desktop_id = ?`,
		pane.PaneID, pane.SessionID, desktopID).Scan(&count); err != nil {
		return false, err
	}
	return count == 1, nil
}

func checkPaneSession(tx *sql.Tx, desktop profiles.Desktop, pane profiles.Pane, persisted bool) (bool, error) {
	var profileID, closedAt string
	known, err := rowFound(tx.QueryRow(`SELECT profile_id, closed_at FROM sessions WHERE id = ?`, pane.SessionID), &profileID, &closedAt)
	if err != nil {
		return false, err
	}
	if !known {
		if persisted {
			return false, nil
		}
		return false, profiles.Errorf(profiles.CodeNotFound, "pane %s names session %s, which does not exist", pane.PaneID, pane.SessionID)
	}
	if closedAt != "" && !persisted {
		return false, profiles.Errorf(profiles.CodeSessionClosed, "pane %s names session %s, which closed at %s", pane.PaneID, pane.SessionID, closedAt)
	}
	if profileID != desktop.ProfileID {
		return false, profiles.Errorf(profiles.CodeCrossProfile, "session %s belongs to profile %q, desktop %s belongs to profile %q; a layout write cannot change membership", pane.SessionID, profileID, desktop.ID, desktop.ProfileID)
	}
	return true, nil
}

func checkTileID(tx *sql.Tx, desktop profiles.Desktop, pane profiles.Pane) error {
	var paneHolder string
	used, err := rowFound(tx.QueryRow(`SELECT desktop_id FROM desktop_panes WHERE pane_id = ?`, pane.PaneID), &paneHolder)
	if err != nil {
		return err
	}
	if used && paneHolder != desktop.ID {
		return profiles.Errorf(profiles.CodeInvalid, "pane id %s is already used on desktop %s", pane.PaneID, paneHolder)
	}
	return nil
}

func refuseSecondTile(tx *sql.Tx, desktop profiles.Desktop, pane profiles.Pane) error {
	for _, other := range desktop.Panes {
		if other.PaneID != pane.PaneID && other.SessionID == pane.SessionID {
			return profiles.Errorf(profiles.CodeAlreadyPlaced, "desktop %s: session %s is placed in tiles %s and %s", desktop.ID, pane.SessionID, other.PaneID, pane.PaneID)
		}
	}
	var holderDesktop, holderTile string
	held, err := rowFound(tx.QueryRow(`SELECT desktop_id, pane_id FROM desktop_panes WHERE session_id = ? AND desktop_id != ? LIMIT 1`, pane.SessionID, desktop.ID), &holderDesktop, &holderTile)
	if err != nil {
		return err
	}
	if held {
		return profiles.Errorf(profiles.CodeAlreadyPlaced, "session %s is already placed in tile %s of desktop %s", pane.SessionID, holderTile, holderDesktop)
	}
	return nil
}

func checkPaneMembership(tx *sql.Tx, desktop profiles.Desktop, arriving map[string]string) error {
	for _, pane := range desktop.Panes {
		persisted, err := panePersisted(tx, desktop.ID, pane)
		if err != nil {
			return err
		}
		sessionKnown, err := checkPaneSession(tx, desktop, pane, persisted)
		if err != nil {
			return err
		}
		if !sessionKnown {
			continue
		}
		if err := checkTileID(tx, desktop, pane); err != nil {
			return err
		}
		if _, carried := arriving[pane.PaneID]; persisted || carried {
			continue
		}
		if err := refuseSecondTile(tx, desktop, pane); err != nil {
			return err
		}
	}
	return nil
}

func paneCreationTimes(tx *sql.Tx, desktopID string) (map[string]string, error) {
	rows, err := tx.Query(`SELECT pane_id, created_at FROM desktop_panes WHERE desktop_id = ?`, desktopID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	createdAt := make(map[string]string)
	for rows.Next() {
		var paneID, at string
		if err := rows.Scan(&paneID, &at); err != nil {
			return nil, err
		}
		createdAt[paneID] = at
	}
	return createdAt, rows.Err()
}

func insertCurrentDesktopPanes(tx *sql.Tx, now string, desktop profiles.Desktop, createdAt map[string]string) error {
	for _, pane := range desktop.Panes {
		at := createdAt[pane.PaneID]
		if at == "" {
			at = now
		}
		if pane.Kind == profiles.PaneKindAgent && pane.RuntimeID != "" {
			if err := bindTerminalTx(tx, pane.RuntimeID, pane.SessionID); err != nil {
				return err
			}
		}
		if _, err := tx.Exec(`
			INSERT INTO desktop_panes (pane_id, desktop_id, kind, session_id, runtime_id, title, status, error, created_at, updated_at)
			VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
			pane.PaneID, desktop.ID, string(pane.Kind), pane.SessionID, pane.RuntimeID, pane.Title, string(pane.Status), pane.Error, at, now); err != nil {
			return err
		}
	}
	return nil
}

func newSplitID() string {
	return newProfileEntityID("split")
}

func settleDesktop(desktop profiles.Desktop, previousTree layouttree.Node) profiles.Desktop {
	desktop = profiles.SettleAfter(desktop, previousTree, profiles.RecentThenPosition)
	for i := range desktop.Panes {
		desktop.Panes[i].DesktopID = desktop.ID
		if desktop.Panes[i].Status == "" {
			desktop.Panes[i].Status = profiles.PaneStatusReady
		}
	}
	return desktop
}

func writeCurrentDesktopArrangement(tx *sql.Tx, now string, desktop *profiles.Desktop) error {
	return writeCurrentArrivingArrangement(tx, now, desktop, nil)
}

func writeCurrentArrivingArrangement(tx *sql.Tx, now string, desktop *profiles.Desktop, arrivingCreatedAt map[string]string) error {
	if err := layouttree.Validate(desktop.Tree); err != nil {
		return profiles.Errorf(profiles.CodeInvalid, "desktop %s: %v", desktop.ID, err)
	}
	previous, err := scanDesktopRow(tx.QueryRow(`SELECT `+desktopColumns+` FROM desktops WHERE id = ?`, desktop.ID))
	if err != nil {
		return err
	}
	desktop.FocusHistory = profiles.Focus(previous, previous.ActivePaneID).FocusHistory
	*desktop = settleDesktop(*desktop, previous.Tree)
	if err := profiles.CheckDesktop(*desktop); err != nil {
		return err
	}
	if err := checkPaneMembership(tx, *desktop, arrivingCreatedAt); err != nil {
		return err
	}
	createdAt, err := paneCreationTimes(tx, desktop.ID)
	if err != nil {
		return err
	}
	maps.Copy(createdAt, arrivingCreatedAt)
	if _, err := tx.Exec(`DELETE FROM desktop_panes WHERE desktop_id = ?`, desktop.ID); err != nil {
		return err
	}
	if err := insertCurrentDesktopPanes(tx, now, *desktop, createdAt); err != nil {
		return err
	}
	return saveDesktop(tx, now, desktop)
}

func (s *Store) EditDesktopArrangement(id string, edit func(desktop profiles.Desktop) (profiles.Desktop, error)) (profiles.Desktop, error) {
	return s.editDesktopInTx(id, func(_ *sql.Tx, desktop profiles.Desktop) (profiles.Desktop, error) {
		return edit(desktop)
	})
}

func (s *Store) editDesktopInTx(id string, edit func(tx *sql.Tx, desktop profiles.Desktop) (profiles.Desktop, error)) (profiles.Desktop, error) {
	var desktop profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		current, err := loadDesktop(tx, id)
		if err != nil {
			return err
		}
		if _, err := loadLiveProfile(tx, current.ProfileID); err != nil {
			return err
		}
		edited, err := edit(tx, current)
		if err != nil {
			return err
		}
		edited.ID, edited.ProfileID, edited.Revision = current.ID, current.ProfileID, current.Revision
		edited.Name, edited.ShortcutSlot, edited.OrderKey = current.Name, current.ShortcutSlot, current.OrderKey
		desktop = edited
		return writeCurrentDesktopArrangement(tx, now, &desktop)
	})
	return desktop, err
}

func placeSessionInTree(tx *sql.Tx, desktop profiles.Desktop, request SessionPlacementRequest, paneID string) (profiles.Desktop, error) {
	anchor := strings.TrimSpace(request.AnchorPaneID)
	if anchor != "" && !layouttree.HasLeaf(desktop.Tree, anchor) {
		return desktop, profiles.Errorf(profiles.CodeNotFound, "anchor leaf %q does not belong to desktop %s", anchor, desktop.ID)
	}
	if anchor == "" {
		anchor = desktop.ActivePaneID
	}
	switch {
	case layouttree.LayoutEmpty(desktop.Tree):
		desktop.Tree = layouttree.DefaultLayout(paneID)
	case anchor == "":
		leaves := layouttree.TileIDs(desktop.Tree)
		next, ok := layouttree.MoveLeafBetweenLayouts(layouttree.DefaultLayout(paneID), desktop.Tree, paneID, "", newProfileEntityID("split"), request.Direction, false, firstChildRatio(request.NewPaneShare, false), "")
		if !ok {
			return desktop, profiles.Errorf(profiles.CodeInvalid, "desktop %s holds only tiles %v and the new pane could not dock beside them", desktop.ID, leaves)
		}
		desktop.Tree = next.TargetLayout
	case request.Direction != layouttree.DirectionHorizontal:
		if !request.Focus {
			anchor = ""
		}
		next, ok := layouttree.PlaceColumn(desktop.Tree, anchor, false, layouttree.DefaultLayout(paneID), newSplitID)
		if !ok {
			return desktop, profiles.Errorf(profiles.CodeNotFound, "anchor leaf %q does not belong to desktop %s", anchor, desktop.ID)
		}
		desktop.Tree = next
	default:
		splitID := newProfileEntityID("split")
		ratio := firstChildRatio(request.NewPaneShare, false)
		next, ok := layouttree.Split(desktop.Tree, anchor, paneID, splitID, request.Direction, ratio)
		if !ok {
			return desktop, profiles.Errorf(profiles.CodeNotFound, "anchor leaf %q does not belong to desktop %s", anchor, desktop.ID)
		}
		if request.NewPaneShare > 0 && request.NewPaneShare < 1 {
			next, _ = layouttree.SetSplitRatio(next, splitID, ratio)
		}
		desktop.Tree = next
	}
	sessionID := protocol.TrimID(request.SessionID)
	kind, runtimeID := cmp.Or(request.Kind, profiles.PaneKindAgent), protocol.TrimID(request.RuntimeID)
	if runtimeID == "" && kind == profiles.PaneKindAgent {
		err := tx.QueryRow(`SELECT terminal_id FROM terminal_bindings WHERE session_id = ? ORDER BY terminal_id LIMIT 1`, sessionID).Scan(&runtimeID)
		if err != nil && !errors.Is(err, sql.ErrNoRows) {
			return desktop, err
		}
		if runtimeID == "" {
			runtimeID = protocol.TerminalID(uuid.NewString())
		}
	}
	desktop.Panes = append(desktop.Panes, profiles.Pane{
		PaneID:    paneID,
		Kind:      kind,
		SessionID: sessionID,
		RuntimeID: runtimeID,
		Title:     strings.TrimSpace(request.Title),
		Status:    request.Status,
	})
	if request.Focus || desktop.ActivePaneID == "" {
		desktop.ActivePaneID = paneID
	}
	return desktop, nil
}

func (s *Store) PlaceSession(request SessionPlacementRequest) (profiles.Desktop, string, error) {
	paneID := newProfileEntityID("pane")
	var desktop profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		current, err := loadDesktop(tx, request.DesktopID)
		if err != nil {
			return err
		}
		if _, err := loadLiveProfile(tx, current.ProfileID); err != nil {
			return err
		}
		desktop, err = placeSessionInTree(tx, current, request, paneID)
		if err != nil {
			return err
		}
		return writeCurrentArrivingArrangement(tx, now, &desktop, request.anotherTile(paneID, now))
	})
	return desktop, paneID, err
}

func loadLaunchDesktop(tx *sql.Tx, profile profiles.Profile, desktopID string) (profiles.Desktop, error) {
	if strings.TrimSpace(desktopID) == "" {
		desktopID = profile.CurrentDesktopID
	}
	desktop, err := loadDesktop(tx, desktopID)
	if err != nil {
		return profiles.Desktop{}, err
	}
	if desktop.ProfileID != profile.ID {
		return profiles.Desktop{}, profiles.Errorf(profiles.CodeCrossProfile, "desktop %s belongs to profile %s, not profile %s", desktop.ID, desktop.ProfileID, profile.ID)
	}
	return desktop, nil
}

func (s *Store) LaunchDesktop(profileID, desktopID string) (profiles.Desktop, error) {
	var desktop profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		profile, err := loadLiveProfile(tx, profileID)
		if err != nil {
			return err
		}
		desktop, err = loadLaunchDesktop(tx, profile, desktopID)
		if err == nil && s.unlistedHome(desktop) {
			desktop, err = loadLaunchDesktop(tx, profile, "")
		}
		return err
	})
	return desktop, err
}

func (s *Store) PlaceLaunchedSession(request SessionPlacementRequest) (profiles.Desktop, string, error) {
	paneID := newProfileEntityID("pane")
	var desktop profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		profileID, err := openSessionProfileID(tx, request.SessionID)
		if err != nil {
			return err
		}
		profile, err := loadLiveProfile(tx, profileID)
		if err != nil {
			return err
		}
		current, err := loadLaunchDesktop(tx, profile, request.DesktopID)
		if err == nil && s.unlistedHome(current) {
			request.AnchorPaneID, request.Focus = "", false
			current, err = loadLaunchDesktop(tx, profile, "")
		}
		if err == nil && request.AnchorPaneID != "" && !layouttree.HasLeaf(current.Tree, request.AnchorPaneID) {
			request.AnchorPaneID, request.Focus = "", false
		}
		if request.DesktopID != "" && profiles.IsNotFound(err) {
			request.AnchorPaneID, request.Focus = "", false
			current, _, err = loadOrCreateNumberedDesktop(tx, now, profile.ID, request.DesktopID)
			if profiles.IsNotFound(err) {
				current, err = loadLaunchDesktop(tx, profile, "")
			}
		}
		if err != nil {
			return err
		}
		desktop, err = placeSessionInTree(tx, current, request, paneID)
		if err != nil {
			return err
		}
		return writeCurrentArrivingArrangement(tx, now, &desktop, request.anotherTile(paneID, now))
	})
	return desktop, paneID, err
}

func withoutPane(panes []profiles.Pane, paneID string) []profiles.Pane {
	kept := make([]profiles.Pane, 0, len(panes))
	for _, pane := range panes {
		if pane.PaneID != paneID {
			kept = append(kept, pane)
		}
	}
	return kept
}

func (s *Store) RemoveLeaf(desktopID, leafID string) (profiles.Desktop, error) {
	return s.EditDesktopArrangement(desktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		next, ok := layouttree.Remove(desktop.Tree, leafID)
		if !ok {
			return desktop, profiles.Errorf(profiles.CodeNotFound, "leaf %q does not belong to desktop %s", leafID, desktopID)
		}
		desktop.Tree = next
		desktop.Panes = withoutPane(desktop.Panes, leafID)
		return desktop, nil
	})
}

func (s *Store) SetDesktopWantedWidth(desktopID, leafID string, cols, areaCols int) (profiles.Desktop, error) {
	if cols < 0 {
		return profiles.Desktop{}, profiles.Errorf(profiles.CodeInvalid, "wanted width %d for leaf %q is negative; send a width in cols, or 0 to clear it", cols, leafID)
	}
	return s.editDesktopInTx(desktopID, func(tx *sql.Tx, desktop profiles.Desktop) (profiles.Desktop, error) {
		traits := layouttree.ColumnTraitsOf(desktop.Tree, leafID)
		traits.WantedCols, traits.WantedAreaCols = cols, areaCols
		next, ok := layouttree.SetColumnTraits(desktop.Tree, leafID, traits)
		if !ok {
			return desktop, profiles.Errorf(profiles.CodeNotFound, "leaf %q does not belong to desktop %s", leafID, desktopID)
		}
		desktop.Tree = next
		return desktop, nil
	})
}

func (s *Store) SetDesktopAccordion(desktopID, leafID string, on bool) (profiles.Desktop, error) {
	return s.EditDesktopArrangement(desktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		at, ok := layouttree.ColumnOf(desktop.Tree, leafID)
		if !ok {
			return desktop, profiles.Errorf(profiles.CodeNotFound, "leaf %q does not belong to desktop %s", leafID, desktopID)
		}
		if on && len(layouttree.LeafIDs(layouttree.Columns(desktop.Tree)[at])) < 2 {
			return desktop, profiles.Errorf(profiles.CodeInvalid, "leaf %q is not in a stack on desktop %s", leafID, desktopID)
		}
		traits := layouttree.ColumnTraitsOf(desktop.Tree, leafID)
		traits.Accordion = on
		desktop.Tree, _ = layouttree.SetColumnTraits(desktop.Tree, leafID, traits)
		return desktop, nil
	})
}

func (s *Store) PopOutLeaf(desktopID, leafID string, frame layouttree.TileWindow) (profiles.Desktop, error) {
	if !(frame.Width > 0 && frame.Height > 0) {
		return profiles.Desktop{}, profiles.Errorf(profiles.CodeInvalid, "tile window frame for leaf %q is %gx%g; send a width and height above 0", leafID, frame.Width, frame.Height)
	}
	return s.EditDesktopArrangement(desktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		next, ok := layouttree.PopOut(desktop.Tree, leafID, frame)
		if !ok {
			return desktop, profiles.Errorf(profiles.CodeNotFound, "leaf %q does not belong to desktop %s", leafID, desktopID)
		}
		desktop.Tree = next
		return desktop, nil
	})
}

func (s *Store) BringBackLeaf(desktopID, leafID string) (profiles.Desktop, error) {
	return s.EditDesktopArrangement(desktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		next, ok := layouttree.BringBack(desktop.Tree, leafID)
		if !ok {
			return desktop, profiles.Errorf(profiles.CodeNotFound, "leaf %q does not belong to desktop %s", leafID, desktopID)
		}
		desktop.Tree = next
		return desktop, nil
	})
}

func (s *Store) SetDesktopSplitRatio(desktopID, splitID string, ratio float64) (profiles.Desktop, error) {
	return s.EditDesktopArrangement(desktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		next, ok := layouttree.SetSplitRatio(desktop.Tree, splitID, ratio)
		if !ok {
			return desktop, profiles.Errorf(profiles.CodeNotFound, "split %q does not belong to desktop %s", splitID, desktopID)
		}
		desktop.Tree = next
		return desktop, nil
	})
}

func (s *Store) MoveLeafInStack(desktopID, leafID string, down bool) (profiles.Desktop, error) {
	return s.EditDesktopArrangement(desktopID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		next, ok := layouttree.MoveInStack(desktop.Tree, leafID, down)
		if !ok {
			neighbour := "above"
			if down {
				neighbour = "below"
			}
			return desktop, profiles.Errorf(profiles.CodeInvalid, "leaf %q has no tile %s it in its stack on desktop %s", leafID, neighbour, desktopID)
		}
		desktop.Tree = next
		return desktop, nil
	})
}

func (r LeafMoveRequest) rowMove() layouttree.RowMove {
	return layouttree.RowMove{
		LeafID:      r.LeafID,
		AnchorID:    r.AnchorID,
		WholeColumn: r.WholeColumn,
		Direction:   r.Direction,
		Before:      r.Before,
		Ratio:       firstChildRatio(r.LeafShare, r.Before),
		NewSplitID:  newSplitID,
	}
}

func (s *Store) moveLeafWithinDesktop(request LeafMoveRequest) (LeafMove, error) {
	desktop, err := s.editDesktopInTx(request.SourceDesktopID, func(tx *sql.Tx, desktop profiles.Desktop) (profiles.Desktop, error) {
		if err := checkMoveLeaves(desktop, desktop, request); err != nil {
			return desktop, err
		}
		next, ok := layouttree.MoveWithinRow(desktop.Tree, request.rowMove())
		if !ok {
			return desktop, profiles.Errorf(profiles.CodeInvalid, "leaf %q could not move beside %q on desktop %s", request.LeafID, request.AnchorID, desktop.ID)
		}
		desktop.Tree = next
		if request.Activate {
			desktop.ActivePaneID = request.LeafID
		}
		return desktop, nil
	})
	return LeafMove{Source: desktop, Target: desktop, FinalLeafID: request.LeafID}, err
}

func loadMoveEnds(tx *sql.Tx, now string, request LeafMoveRequest) (profiles.Desktop, profiles.Desktop, error) {
	source, err := loadDesktop(tx, request.SourceDesktopID)
	if err != nil {
		return profiles.Desktop{}, profiles.Desktop{}, err
	}
	target, err := moveDestination(tx, now, source.ProfileID, request)
	if err != nil {
		return profiles.Desktop{}, profiles.Desktop{}, err
	}
	if source.ProfileID != target.ProfileID {
		return profiles.Desktop{}, profiles.Desktop{}, profiles.Errorf(profiles.CodeCrossProfile, "desktop %s belongs to profile %s and desktop %s to profile %s; a move between desktops cannot change membership", source.ID, source.ProfileID, target.ID, target.ProfileID)
	}
	if _, err := loadLiveProfile(tx, source.ProfileID); err != nil {
		return profiles.Desktop{}, profiles.Desktop{}, err
	}
	return source, target, nil
}

func moveDestination(tx *sql.Tx, now, profileID string, request LeafMoveRequest) (profiles.Desktop, error) {
	targetID, slot := request.TargetDesktopID, request.TargetShortcutSlot
	switch {
	case targetID != "" && slot != 0:
		return profiles.Desktop{}, profiles.Errorf(profiles.CodeInvalid, "a move needs a target desktop or shortcut slot, not both")
	case targetID == "" && slot == 0:
		slot, err := lowestFreeShortcutSlot(tx, profileID)
		if err != nil {
			return profiles.Desktop{}, err
		}
		return insertDesktop(tx, now, profileID, "", slot)
	case targetID == "":
		if err := profiles.ValidateShortcutSlot(slot); err != nil {
			return profiles.Desktop{}, err
		}
		targetID = profiles.NumberedDesktopID(profileID, slot)
	}
	desktop, _, err := loadOrCreateNumberedDesktop(tx, now, profileID, targetID)
	return desktop, err
}

func handOverPane(source, target *profiles.Desktop, leafID, finalLeafID string) {
	for _, pane := range source.Panes {
		if pane.PaneID == leafID {
			pane.PaneID = finalLeafID
			target.Panes = append(target.Panes, pane)
		}
	}
	source.Panes = withoutPane(source.Panes, leafID)
}

type LeafFollower struct {
	PaneID       string
	BesidePaneID string
}

func (s *Store) MoveLeaf(request LeafMoveRequest) (LeafMove, error) {
	return s.MoveLeafGroup(request, nil)
}

func (s *Store) MoveLeafGroup(request LeafMoveRequest, dispatchers map[protocol.SessionID]protocol.SessionID) (LeafMove, error) {
	if request.SourceDesktopID == request.TargetDesktopID && !request.UseActiveAnchor {
		return s.moveLeafWithinDesktop(request)
	}
	var result LeafMove
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		source, target, err := loadMoveEnds(tx, now, request)
		if err != nil {
			return err
		}
		request.TargetDesktopID = target.ID
		if request.UseActiveAnchor {
			request.AnchorID = target.ActivePaneID
			request.Direction = layouttree.DirectionVertical
		}
		if source.ID == target.ID {
			result = LeafMove{Source: source, Target: target, FinalLeafID: request.LeafID}
			if !layouttree.HasLeaf(source.Tree, request.LeafID) {
				return profiles.Errorf(profiles.CodeNotFound, "leaf %q does not belong to desktop %s", request.LeafID, source.ID)
			}
			return nil
		}
		result, err = moveLeafGroupBetweenDesktops(tx, now, source, target, request, movedLeafFollowers(source, request, dispatchers))
		return err
	})
	return result, err
}

func recordArrivingPane(tx *sql.Tx, arrivals map[string]string, sourceID, targetID string) error {
	var createdAt string
	if _, err := rowFound(tx.QueryRow(`SELECT created_at FROM desktop_panes WHERE pane_id = ?`, sourceID), &createdAt); err != nil {
		return err
	}
	arrivals[targetID] = createdAt
	return nil
}

func moveLeafGroupBetweenDesktops(tx *sql.Tx, now string, source, target profiles.Desktop, request LeafMoveRequest, followers []LeafFollower) (LeafMove, error) {
	arrivals := map[string]string{}
	movedIDs := map[string]string{}
	var carried []layouttree.MovedLeaf
	arrange := func(source, target profiles.Desktop, request LeafMoveRequest) (LeafMove, error) {
		move, moved, err := arrangeLeafBetweenDesktops(source, target, request)
		if err != nil {
			return LeafMove{}, err
		}
		for _, leaf := range moved {
			if err := recordArrivingPane(tx, arrivals, leaf.From, leaf.To); err != nil {
				return LeafMove{}, err
			}
			movedIDs[leaf.From] = leaf.To
			carried = append(carried, leaf)
		}
		return move, nil
	}
	result, err := arrange(source, target, request)
	if err != nil {
		return LeafMove{}, err
	}
	for start := 0; start < len(followers); {
		end := start + 1
		for end < len(followers) && followers[end].BesidePaneID == followers[start].BesidePaneID {
			end++
		}
		for _, follower := range slices.Backward(followers[start:end]) {
			if _, alreadyMoved := movedIDs[follower.PaneID]; alreadyMoved {
				continue
			}
			anchorID := movedIDs[follower.BesidePaneID]
			if anchorID == "" {
				return LeafMove{}, profiles.Errorf(profiles.CodeInvalid, "delegate pane %q has no moved dispatcher pane %q", follower.PaneID, follower.BesidePaneID)
			}
			moved, err := arrange(result.Source, result.Target, LeafMoveRequest{
				SourceDesktopID: request.SourceDesktopID,
				TargetDesktopID: request.TargetDesktopID,
				LeafID:          follower.PaneID,
				AnchorID:        anchorID,
				Direction:       layouttree.DirectionVertical,
			})
			if err != nil {
				return LeafMove{}, err
			}
			result.Source, result.Target = moved.Source, moved.Target
		}
		start = end
	}
	if err := writeCurrentDesktopArrangement(tx, now, &result.Source); err != nil {
		return LeafMove{}, err
	}
	if err := writeCurrentArrivingArrangement(tx, now, &result.Target, arrivals); err != nil {
		return LeafMove{}, err
	}
	result.Moved = carried
	return result, nil
}

func arrangeLeafBetweenDesktops(source, target profiles.Desktop, request LeafMoveRequest) (LeafMove, []layouttree.MovedLeaf, error) {
	if err := checkMoveLeaves(source, target, request); err != nil {
		return LeafMove{}, nil, err
	}
	moved, ok := layouttree.MoveBetweenRows(source.Tree, target.Tree, request.rowMove(), uuid.NewString())
	if !ok {
		return LeafMove{}, nil, profiles.Errorf(profiles.CodeInvalid, "leaf %q could not move from desktop %s beside %q on desktop %s", request.LeafID, source.ID, request.AnchorID, target.ID)
	}
	source.Tree, target.Tree = moved.SourceLayout, moved.TargetLayout
	finalLeafID := ""
	for _, leaf := range moved.Moved {
		handOverPane(&source, &target, leaf.From, leaf.To)
		if leaf.From == request.LeafID {
			finalLeafID = leaf.To
		}
	}
	if request.Activate {
		target.ActivePaneID = finalLeafID
	}
	return LeafMove{Source: source, Target: target, FinalLeafID: finalLeafID}, moved.Moved, nil
}

type SessionDesktopMove struct {
	Move    LeafMove
	Placed  bool
	Created bool
}

func (s *Store) MoveTerminalToDesktop(terminal protocol.TerminalID, sessionID protocol.SessionID, targetDesktopID, title string) (SessionDesktopMove, error) {
	if terminal == "" {
		return SessionDesktopMove{}, errNoTerminal
	}
	var result SessionDesktopMove
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		profileID, err := openSessionProfileID(tx, sessionID)
		if err != nil {
			return err
		}
		target, created, err := loadOrCreateNumberedDesktop(tx, now, profileID, targetDesktopID)
		if err != nil {
			return err
		}
		if target.ProfileID != profileID {
			return profiles.Errorf(profiles.CodeCrossProfile, "desktop %s belongs to profile %s, and session %s to profile %s; a move between desktops cannot change membership", target.ID, target.ProfileID, sessionID, profileID)
		}
		profile, err := loadLiveProfile(tx, profileID)
		if err != nil {
			return err
		}
		var tile sessionTile
		found, err := rowFound(tx.QueryRow(`SELECT desktop_id, pane_id FROM desktop_panes WHERE runtime_id = ?`, terminal), &tile.desktopID, &tile.tileID)
		if err != nil {
			return err
		}
		if !found {
			paneID := newProfileEntityID("pane")
			desktop, err := placeSessionInTree(tx, target, SessionPlacementRequest{SessionID: sessionID, RuntimeID: terminal, Direction: layouttree.DirectionVertical, Title: title, Status: profiles.PaneStatusReady}, paneID)
			if err != nil {
				return err
			}
			if err := writeCurrentDesktopArrangement(tx, now, &desktop); err != nil {
				return err
			}
			result = SessionDesktopMove{Move: LeafMove{Target: desktop, FinalLeafID: paneID}, Placed: true, Created: created}
			return nil
		}
		if tile.desktopID == target.ID {
			result = SessionDesktopMove{Move: LeafMove{Target: target, FinalLeafID: tile.tileID}}
			return nil
		}
		source, err := loadDesktop(tx, tile.desktopID)
		if err != nil {
			return err
		}
		move, err := moveLeafGroupBetweenDesktops(tx, now, source, target, LeafMoveRequest{
			LeafID: tile.tileID, AnchorID: target.ActivePaneID, Direction: layouttree.DirectionVertical,
			Activate: source.ActivePaneID == tile.tileID && target.ID != profile.CurrentDesktopID,
		}, nil)
		result = SessionDesktopMove{Move: move, Created: created}
		return err
	})
	return result, err
}

func openSessionProfileID(tx *sql.Tx, sessionID protocol.SessionID) (string, error) {
	var (
		profileID string
		closedAt  string
	)
	known, err := rowFound(tx.QueryRow(`SELECT profile_id, closed_at FROM sessions WHERE id = ?`, sessionID), &profileID, &closedAt)
	if err != nil {
		return "", err
	}
	if !known {
		return "", profiles.Errorf(profiles.CodeNotFound, "session %q does not exist", sessionID)
	}
	if closedAt != "" {
		return "", profiles.Errorf(profiles.CodeSessionClosed, "session %s closed at %s; closed sessions keep their profile as history", sessionID, closedAt)
	}
	return profileID, nil
}

func (s *Store) TileProfileID(tileID string) (string, error) {
	tileID = strings.TrimSpace(tileID)
	if tileID == "" {
		return "", nil
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	var profileID string
	err := s.home.db.QueryRow(
		`SELECT d.profile_id FROM desktop_panes p JOIN desktops d ON d.id = p.desktop_id WHERE p.pane_id = ? LIMIT 1`,
		tileID,
	).Scan(&profileID)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	return profileID, err
}

func (s *Store) SessionProfileID(sessionID protocol.SessionID) (string, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if row, ok := s.sessions[sessionID]; ok && row != nil && row.ProfileID != "" {
		return row.ProfileID, nil
	}
	if s.home.db == nil {
		return "", profiles.Errorf(profiles.CodeNotFound, "session %q does not exist", sessionID)
	}
	var profileID string
	q, _ := s.sessionReadDBLocked(sessionID)
	err := q.QueryRow(`SELECT profile_id FROM sessions WHERE id = ?`, sessionID).Scan(&profileID)
	if errors.Is(err, sql.ErrNoRows) {
		return "", profiles.Errorf(profiles.CodeNotFound, "session %q does not exist", sessionID)
	}
	return profileID, err
}

func (s *Store) SessionPlacement(sessionID protocol.SessionID) (profiles.Placement, bool, error) {
	var placement profiles.Placement
	found := false
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		var err error
		found, err = rowFound(tx.QueryRow(`
			SELECT d.profile_id, p.desktop_id, p.pane_id
			FROM desktop_panes p JOIN desktops d ON d.id = p.desktop_id
			WHERE p.session_id = ? ORDER BY p.created_at DESC, p.pane_id DESC LIMIT 1`, sessionID), &placement.ProfileID, &placement.DesktopID, &placement.PaneID)
		return err
	})
	return placement, found, err
}

type sessionTile struct {
	desktopID, tileID, terminal string
}

func sessionTiles(tx *sql.Tx, sessionID protocol.SessionID) ([]sessionTile, error) {
	rows, err := tx.Query(`SELECT desktop_id, pane_id, runtime_id FROM desktop_panes WHERE session_id = ? ORDER BY created_at DESC, pane_id DESC`, sessionID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var tiles []sessionTile
	for rows.Next() {
		var tile sessionTile
		if err := rows.Scan(&tile.desktopID, &tile.tileID, &tile.terminal); err != nil {
			return nil, err
		}
		tiles = append(tiles, tile)
	}
	return tiles, rows.Err()
}

func removeSessionPlacement(tx *sql.Tx, now string, sessionID protocol.SessionID) ([]profiles.Desktop, error) {
	return removeSessionTiles(tx, now, sessionID, nil)
}

func removeSessionTiles(tx *sql.Tx, now string, sessionID protocol.SessionID, keep map[string]bool) ([]profiles.Desktop, error) {
	tiles, err := sessionTiles(tx, sessionID)
	if err != nil {
		return nil, err
	}
	var changed []profiles.Desktop
	for _, tile := range tiles {
		if keep[tile.terminal] {
			continue
		}
		desktop, err := removeTile(tx, now, tile)
		if err != nil {
			return nil, err
		}
		changed = slices.DeleteFunc(changed, func(d profiles.Desktop) bool { return d.ID == desktop.ID })
		changed = append(changed, desktop)
	}
	return changed, nil
}

func removeTile(tx *sql.Tx, now string, tile sessionTile) (profiles.Desktop, error) {
	desktop, err := loadDesktop(tx, tile.desktopID)
	if err != nil {
		return desktop, err
	}
	next, ok := layouttree.Remove(desktop.Tree, tile.tileID)
	if !ok {
		return desktop, profiles.Errorf(profiles.CodeInvalid, "pane %s has a row on desktop %s but no leaf in its tree", tile.tileID, tile.desktopID)
	}
	desktop.Tree = next
	desktop.Panes = withoutPane(desktop.Panes, tile.tileID)
	return desktop, writeCurrentDesktopArrangement(tx, now, &desktop)
}

func (s *Store) RemoveTerminalTile(terminal protocol.TerminalID) (desktop profiles.Desktop, removed bool, err error) {
	if terminal == "" {
		return profiles.Desktop{}, false, errNoTerminal
	}
	err = s.profilesTx(func(tx *sql.Tx, now string) error {
		if _, err := tx.Exec(`DELETE FROM terminal_bindings WHERE terminal_id = ?`, terminal); err != nil {
			return err
		}
		var tile sessionTile
		found, err := rowFound(tx.QueryRow(`SELECT desktop_id, pane_id FROM desktop_panes WHERE runtime_id = ?`, terminal), &tile.desktopID, &tile.tileID)
		if err != nil || !found {
			return err
		}
		desktop, err = removeTile(tx, now, tile)
		removed = err == nil
		return err
	})
	return desktop, removed, err
}

func (s *Store) unplaceSessionLocked(at time.Time, sessionID protocol.SessionID) error {
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	now := at.Format(sortableTimeFormat)
	if _, err := removeSessionPlacement(tx, now, sessionID); err != nil {
		return err
	}
	emptied, err := stampEmptyDesktops(tx, now)
	if err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	s.announceTerminalBindingsLocked()
	if emptied {
		s.announceEmptyDesktop(at)
	}
	return nil
}

func (s *Store) unplaceSessionsLocked(reason, where string, args ...any) {
	sessionIDs, err := queryColumn[string](s.home.db, `SELECT DISTINCT session_id FROM desktop_panes WHERE `+where, args...)
	if err != nil {
		log.Printf("[store] %s: listing placed sessions: %v", reason, err)
		return
	}
	at := stepclock.Process().Wall().UTC()
	for _, id := range sessionIDs {
		if err := s.unplaceSessionLocked(at, protocol.SessionID(id)); err != nil {
			log.Printf("[store] %s: removing the pane of session %s: %v", reason, id, err)
		}
	}
}

func (s *Store) RemoveSessionPlacement(sessionID protocol.SessionID) ([]profiles.Desktop, error) {
	var desktops []profiles.Desktop
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		var err error
		desktops, err = removeSessionPlacement(tx, now, sessionID)
		return err
	})
	return desktops, err
}

func movedLeafFollowers(source profiles.Desktop, request LeafMoveRequest, dispatchers map[protocol.SessionID]protocol.SessionID) []LeafFollower {
	if !request.WholeColumn {
		return sameDesktopFollowers(source, request.LeafID, dispatchers)
	}
	at, ok := layouttree.ColumnOf(source.Tree, request.LeafID)
	if !ok {
		return nil
	}
	var followers []LeafFollower
	for _, leafID := range layouttree.LeafIDs(layouttree.Columns(source.Tree)[at]) {
		followers = append(followers, sameDesktopFollowers(source, leafID, dispatchers)...)
	}
	return followers
}

func sameDesktopFollowers(source profiles.Desktop, rootPaneID string, dispatchers map[protocol.SessionID]protocol.SessionID) []LeafFollower {
	if len(dispatchers) == 0 {
		return nil
	}
	panes := make(map[string]profiles.Pane, len(source.Panes))
	for _, pane := range source.Panes {
		panes[pane.PaneID] = pane
	}
	root := panes[rootPaneID]
	if root.SessionID == "" {
		return nil
	}
	delegates := make(map[protocol.SessionID][]profiles.Pane)
	for _, leafID := range layouttree.LeafIDs(source.Tree) {
		pane := panes[leafID]
		if dispatcher := dispatchers[pane.SessionID]; dispatcher != "" {
			delegates[dispatcher] = append(delegates[dispatcher], pane)
		}
	}
	queue := []profiles.Pane{root}
	seen := map[protocol.SessionID]bool{root.SessionID: true}
	var followers []LeafFollower
	for i := 0; i < len(queue); i++ {
		dispatcher := queue[i]
		for _, pane := range delegates[dispatcher.SessionID] {
			if seen[pane.SessionID] {
				continue
			}
			seen[pane.SessionID] = true
			queue = append(queue, pane)
			followers = append(followers, LeafFollower{PaneID: pane.PaneID, BesidePaneID: dispatcher.PaneID})
		}
	}
	return followers
}

func checkMoveLeaves(source, target profiles.Desktop, request LeafMoveRequest) error {
	if !layouttree.HasLeaf(source.Tree, request.LeafID) {
		return profiles.Errorf(profiles.CodeNotFound, "leaf %q does not belong to desktop %s", request.LeafID, source.ID)
	}
	if request.AnchorID != "" && !layouttree.HasLeaf(target.Tree, request.AnchorID) {
		return profiles.Errorf(profiles.CodeNotFound, "anchor %q does not belong to desktop %s", request.AnchorID, target.ID)
	}
	return nil
}
