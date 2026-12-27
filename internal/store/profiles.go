package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"log"
	"maps"
	"slices"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

type LeafMove struct {
	Source      profiles.Desktop
	Target      profiles.Desktop
	FinalLeafID string
	Moved       []protocol.LeafMoved
}

type moveBatch struct {
	leaves []protocol.LeafMoved
	next   *moveBatch
}

func newProfileEntityID(prefix string) string {
	return prefix + "-" + uuid.NewString()
}

func (s *Store) profilesTx(fn func(tx *sql.Tx, now string) error) error {
	return s.profilesMoveTx(nil, fn)
}

func (s *Store) profilesMoveTx(move *LeafMove, fn func(tx *sql.Tx, now string) error) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return profiles.Errorf(profiles.CodeUnavailable, "profiles need the SQLite store")
	}
	s.profilesSeq++
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	at := stepclock.Process().Wall().UTC()
	now := at.Format(sortableTimeFormat)
	if err := fn(tx, now); err != nil {
		return err
	}
	emptied, err := stampEmptyDesktops(tx, now)
	if err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	if move != nil && len(move.Moved) > 0 {
		id := move.Source.ProfileID
		if tail := s.profileMoves[id]; tail != nil {
			tail.leaves = move.Moved
			tail.next = &moveBatch{}
			s.profileMoves[id] = tail.next
		}
	}
	s.announceTerminalBindingsLocked()
	if emptied {
		s.announceEmptyDesktop(at)
	}
	return nil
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

func withoutPane(panes []profiles.Pane, paneID string) []profiles.Pane {
	kept := make([]profiles.Pane, 0, len(panes))
	for _, pane := range panes {
		if pane.PaneID != paneID {
			kept = append(kept, pane)
		}
	}
	return kept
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
