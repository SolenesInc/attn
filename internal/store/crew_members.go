package store

import (
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/who"
)

type CrewIdentity struct {
	Key       string
	ProfileID string
	Name      string
	Retired   bool
	Chief     bool
}

func (s *Store) CrewIdentities() (map[string]CrewIdentity, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, profiles.Errorf(profiles.CodeUnavailable, "crew members need the SQLite store")
	}
	rows, err := s.home.db.Query(`SELECT m.member_key, m.profile_id, m.name, m.retired_at != '', COALESCE(p.chief_member = m.member_key, 0)
		FROM crew_members m LEFT JOIN profiles p ON p.id = m.profile_id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	identities := make(map[string]CrewIdentity)
	for rows.Next() {
		var m CrewIdentity
		if err := rows.Scan(&m.Key, &m.ProfileID, &m.Name, &m.Retired, &m.Chief); err != nil {
			return nil, err
		}
		identities[m.Key] = m
	}
	return identities, rows.Err()
}

func (s *Store) CrewProfile(key string) (string, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return "", profiles.Errorf(profiles.CodeUnavailable, "profiles need the SQLite store")
	}
	var profileID string
	err := s.home.db.QueryRow(`SELECT profile_id FROM crew_members WHERE member_key = ?`, key).Scan(&profileID)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	return profileID, err
}

func (s *Store) EnsureCrewMember(key, profileID string) (CrewIdentity, error) {
	identity := CrewIdentity{Key: key}
	err := s.profilesTx(func(tx *sql.Tx, now string) error {
		err := tx.QueryRow(`SELECT profile_id, name FROM crew_members WHERE member_key = ?`, key).Scan(&identity.ProfileID, &identity.Name)
		if !errors.Is(err, sql.ErrNoRows) {
			return err
		}
		if _, err := loadLiveProfile(tx, profileID); err != nil {
			return err
		}
		names, err := queryColumn[string](tx, `SELECT lower(name) FROM crew_members WHERE profile_id = ?`, profileID)
		if err != nil {
			return err
		}
		taken := make(map[string]bool, len(names))
		for _, name := range names {
			taken[name] = true
		}
		identity.ProfileID = profileID
		identity.Name = crew.UnusedName(crew.NameFromKey(key), func(name string) bool { return taken[strings.ToLower(name)] })
		if _, err := tx.Exec(`INSERT INTO crew_members(member_key, profile_id, name) VALUES (?, ?, ?)`, key, profileID, identity.Name); err != nil {
			return err
		}
		return startOnOwnDesktop(tx, "crew", key)
	})
	return identity, err
}

func (s *Store) CreateCrewMember(identity CrewIdentity) error {
	if err := crew.ValidateName(identity.Name); err != nil {
		return err
	}
	return s.profilesTx(func(tx *sql.Tx, now string) error {
		if _, err := loadLiveProfile(tx, identity.ProfileID); err != nil {
			return err
		}
		if _, err := tx.Exec(`INSERT INTO crew_members(member_key, profile_id, name) VALUES (?, ?, ?)`, identity.Key, identity.ProfileID, identity.Name); err != nil {
			return err
		}
		return startOnOwnDesktop(tx, "crew", identity.Key)
	})
}

func (s *Store) ProfileChiefMembers() (map[string]string, error) {
	chiefs := map[string]string{}
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		rows, err := tx.Query(`SELECT id, chief_member FROM profiles WHERE deleted_at = ''`)
		if err != nil {
			return err
		}
		defer rows.Close()
		for rows.Next() {
			var profileID, key string
			if err := rows.Scan(&profileID, &key); err != nil {
				return err
			}
			chiefs[profileID] = key
		}
		return rows.Err()
	})
	return chiefs, err
}

func (s *Store) CreateChiefMember(profileID, key string) error {
	return s.profilesTx(func(tx *sql.Tx, now string) error {
		if _, err := loadLiveProfile(tx, profileID); err != nil {
			return err
		}
		result, err := tx.Exec(`UPDATE profiles SET chief_member = ? WHERE id = ? AND chief_member = ''`, key, profileID)
		if err != nil {
			return err
		}
		if changed, err := result.RowsAffected(); err != nil || changed == 0 {
			if err == nil {
				err = fmt.Errorf("profile %s already has a Chief", profileID)
			}
			return err
		}
		if _, err := tx.Exec(`INSERT INTO crew_members(member_key, profile_id, name) VALUES (?, ?, ?)`, key, profileID, crew.ChiefName); err != nil {
			return err
		}
		return startOnOwnDesktop(tx, "crew", key)
	})
}

func (s *Store) StartChiefOnOwnDesktop(key string) error {
	return s.profilesTx(func(tx *sql.Tx, _ string) error {
		return startOnOwnDesktop(tx, "crew", key)
	})
}

func (s *Store) DeleteCrewMember(key string) error {
	return s.profilesTx(func(tx *sql.Tx, _ string) error {
		if _, err := tx.Exec(`DELETE FROM launch_desktops WHERE kind = 'crew' AND item_id = ?`, key); err != nil {
			return err
		}
		_, err := tx.Exec(`DELETE FROM crew_members WHERE member_key = ?`, key)
		return err
	})
}

type CrewRetirement struct {
	AlreadyRetired bool
	RemovedWatches int
	ClosedAsks     []string
}

type CrewRetireFacts struct {
	Updated   string
	AskClosed string
}

func (s *Store) RetireCrewMember(key who.MemberKey, at time.Time, facts ...CrewRetireFacts) (CrewRetirement, error) {
	var retirement CrewRetirement
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		result, err := tx.Exec(`UPDATE crew_members SET retired_at = ? WHERE member_key = ? AND retired_at = ''`, at.UTC().Format(time.RFC3339Nano), key.String())
		if err != nil {
			return err
		}
		changed, err := result.RowsAffected()
		if err != nil {
			return err
		}
		retirement.AlreadyRetired = changed == 0
		result, err = tx.Exec(`DELETE FROM garden_seed_watches WHERE watcher = ?`, who.Member(key))
		if err != nil {
			return err
		}
		removed, err := result.RowsAffected()
		if err != nil {
			return err
		}
		retirement.RemovedWatches = int(removed)
		retirement.ClosedAsks, err = closeAsksTo(tx, who.Member(key).Address())
		if err != nil {
			return err
		}
		if len(facts) > 0 {
			f := facts[0]
			if f.Updated != "" {
				if _, err := appendBusEventWith(tx, BusEvent{Name: f.Updated, Subject: key.String()}, at); err != nil {
					return err
				}
			}
			if err := appendFactsForIDs(tx, f.AskClosed, retirement.ClosedAsks, at); err != nil {
				return err
			}
		}
		return nil
	})
	return retirement, err
}

func (s *Store) RestoreCrewMember(key string, facts ...BusEvent) (bool, error) {
	restored := false
	err := s.profilesTx(func(tx *sql.Tx, _ string) error {
		result, err := tx.Exec(`UPDATE crew_members SET retired_at = '' WHERE member_key = ? AND retired_at != ''`, key)
		if err != nil {
			return err
		}
		changed, err := result.RowsAffected()
		if err != nil {
			return err
		}
		restored = changed != 0
		if restored {
			_, err = appendBusEventsWith(tx, facts, stepclock.Process().Wall())
		}
		return err
	})
	return restored, err
}

func (s *Store) RenameCrewMember(key, name string, facts ...BusEvent) (previous string, err error) {
	err = s.profilesTx(func(tx *sql.Tx, _ string) error {
		previous, err = renameCrewMember(tx, key, name)
		if err != nil {
			return err
		}
		_, err = appendBusEventsWith(tx, facts, stepclock.Process().Wall())
		return err
	})
	return previous, err
}

type CrewHomeMove struct {
	Documents []DocumentCommit
	From      string
	To        string
}

const homeSessionsInDirectory = `host = ? AND (directory = ? OR substr(directory, 1, length(?) + 1) = ? || '/')`

func (s *Store) HomeSessionsInDirectory(dir string) ([]protocol.SessionID, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(`SELECT id FROM sessions WHERE `+homeSessionsInDirectory, s.MachineID(), dir, dir, dir)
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

func (s *Store) MoveCrewHome(move CrewHomeMove, now time.Time, extra ...BusEvent) ([]DocumentWriteResult, error) {
	results, _, err := s.commitDocumentWrites(move.Documents, extra, now, false, move.followSessions(s.MachineID()))
	return results, err
}

func (s *Store) RenameCrewMemberMovingHome(key, name string, move CrewHomeMove, now time.Time, extra ...BusEvent) (previous string, written []DocumentWriteResult, err error) {
	tables := make([]string, len(move.Documents))
	for i, commit := range move.Documents {
		if tables[i], err = s.documentTable(commit.Write.Schema); err != nil {
			return "", nil, err
		}
	}
	err = s.profilesTx(func(tx *sql.Tx, _ string) error {
		if previous, err = renameCrewMember(tx, key, name); err != nil {
			return err
		}
		if written, _, err = commitDocumentWritesWith(tx, &s.home.writes.documents, move.Documents, tables, now); err != nil {
			return err
		}
		if _, err = move.followSessionsOn(tx, s.MachineID()); err != nil {
			return err
		}
		_, err = appendBusEventsWith(tx, extra, now)
		return err
	})
	return previous, written, err
}

func (m CrewHomeMove) followSessions(machine string) func(*sql.Tx) (bool, error) {
	return func(tx *sql.Tx) (bool, error) {
		return m.followSessionsOn(tx, machine)
	}
}

func (m CrewHomeMove) followSessionsOn(tx *sql.Tx, machine string) (bool, error) {
	result, err := tx.Exec(`UPDATE sessions SET directory = ? || substr(directory, length(?) + 1) WHERE `+homeSessionsInDirectory,
		m.To, m.From, machine, m.From, m.From, m.From)
	if err != nil {
		return false, fmt.Errorf("move saved session directories from %s to %s: %w", m.From, m.To, err)
	}
	moved, err := result.RowsAffected()
	return moved != 0, err
}

func renameCrewMember(tx *sql.Tx, key, name string) (previous string, err error) {
	var profileID string
	err = tx.QueryRow(`SELECT profile_id, name FROM crew_members WHERE member_key = ?`, key).Scan(&profileID, &previous)
	if errors.Is(err, sql.ErrNoRows) {
		return "", fmt.Errorf("crew member %s has no identity record", key)
	}
	if err != nil {
		return "", err
	}
	var holder string
	err = tx.QueryRow(`SELECT name FROM crew_members WHERE profile_id = ? AND name = ? COLLATE NOCASE AND member_key != ?`, profileID, name, key).Scan(&holder)
	if err == nil {
		return "", fmt.Errorf("the name %q is already taken by %s in this profile", name, holder)
	}
	if !errors.Is(err, sql.ErrNoRows) {
		return "", err
	}
	if _, err = tx.Exec(`UPDATE crew_members SET name = ? WHERE member_key = ?`, name, key); err != nil {
		return previous, err
	}
	return previous, renameEphemeralLaunchDesktop(tx, "crew", key, name)
}

func (s *Store) MemberLatestSession(key string) (protocol.SessionID, error) {
	if s.home.db == nil {
		return "", nil
	}
	var id protocol.SessionID
	err := s.home.db.QueryRow(`SELECT latest_session FROM crew_members WHERE member_key = ?`, key).Scan(&id)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	return id, err
}

func (s *Store) RecordMemberSession(key string, id protocol.SessionID) error {
	return s.profilesTx(func(tx *sql.Tx, _ string) error {
		return recordMemberSessionTx(tx, key, id)
	})
}

func recordMemberSessionTx(tx *sql.Tx, key string, id protocol.SessionID) error {
	var stored string
	if err := tx.QueryRow(`SELECT member_key FROM sessions WHERE id = ?`, id).Scan(&stored); err != nil {
		return fmt.Errorf("record session %s for crew member %s: %w", id, key, err)
	}
	if stored != "" && stored != key {
		return fmt.Errorf("session %s already belongs to crew member %s", id, stored)
	}
	if _, err := tx.Exec(`UPDATE sessions SET member_key = ? WHERE id = ?`, key, id); err != nil {
		return err
	}
	_, err := tx.Exec(`UPDATE crew_members SET latest_session = ? WHERE member_key = ?`, id, key)
	return err
}

func (s *Store) SessionMemberKey(id protocol.SessionID) (string, error) {
	if s.home.db == nil {
		return "", nil
	}
	var key string
	err := s.home.db.QueryRow(`SELECT member_key FROM sessions WHERE id = ?`, id).Scan(&key)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	return key, err
}
