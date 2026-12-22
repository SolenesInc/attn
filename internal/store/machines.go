package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

type Machine struct {
	ID                string
	Name              string
	Transport         string
	Destination       string
	HostKey           string
	DaemonID          string
	Home              string
	Platform          string
	AddedAt           string
	ProjectsDirectory string
	Groups            []string
}

func (s *Store) MachineID() string { return s.machine.MachineID() }

func (s *Store) WireHost(machine string) *string {
	if machine == "" || machine == s.MachineID() {
		return nil
	}
	return protocol.Ptr(machine)
}

func (s *Store) StoredHost(host *string) string {
	if h := protocol.Deref(host); h != "" {
		return h
	}
	return s.MachineID()
}

func readSelfMachineID(db *sql.DB) (string, error) {
	var id string
	err := db.QueryRow(`SELECT id FROM machines WHERE transport = 'self'`).Scan(&id)
	if err != nil && !machinesTableExists(db) {
		return "", nil
	}
	if err != nil {
		return "", fmt.Errorf("this database names no machine of its own: %w", err)
	}
	return id, nil
}

func machinesTableExists(db interface {
	QueryRow(string, ...any) *sql.Row
}) bool {
	var n int
	return db.QueryRow(`SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'machines'`).Scan(&n) == nil && n == 1
}

const TransportReverse = "reverse"

func (m Machine) Reverse() bool { return m.Transport == TransportReverse }

func (s *Store) AddOutpost(name, destination string, factForID ...func(string) BusEvent) (Machine, error) {
	now := stepclock.Process().Wall()
	row := Machine{ID: uuid.NewString(), Name: name, Transport: "ssh", Destination: destination, AddedAt: now.UTC().Format(time.RFC3339Nano)}
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return Machine{}, err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`INSERT INTO machines (id,name,transport,destination,added_at) VALUES (?,?,'ssh',?,?)`, row.ID, row.Name, row.Destination, row.AddedAt); err != nil {
		return Machine{}, err
	}
	var facts []BusEvent
	for _, build := range factForID {
		if build != nil {
			facts = append(facts, build(row.ID))
		}
	}
	if _, err := appendBusEventsWith(tx, facts, now); err != nil {
		return Machine{}, err
	}
	if err := tx.Commit(); err != nil {
		return Machine{}, err
	}
	return row, nil
}

func (s *Store) AddReverseMachine(id, name, hostKey, daemonID string, facts ...BusEvent) (Machine, error) {
	now := stepclock.Process().Wall()
	stamp := now.UTC().Format(time.RFC3339Nano)
	row := Machine{ID: id, Name: name, Transport: TransportReverse, HostKey: hostKey, DaemonID: daemonID, AddedAt: stamp}
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return Machine{}, err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`INSERT INTO machines (id,name,transport,host_key,daemon_id,added_at,paired_at) VALUES (?,?,'reverse',?,?,?,?)`, id, name, hostKey, daemonID, stamp, stamp); err != nil {
		return Machine{}, err
	}
	if _, err := appendBusEventsWith(tx, facts, now); err != nil {
		return Machine{}, err
	}
	if err := tx.Commit(); err != nil {
		return Machine{}, err
	}
	return row, nil
}

func (s *Store) SelfMachine() (Machine, error) {
	var row Machine
	var groups string
	err := s.home.db.QueryRow(`SELECT id,name,transport,added_at,groups FROM machines WHERE transport = 'self'`).Scan(&row.ID, &row.Name, &row.Transport, &row.AddedAt, &groups)
	if err != nil {
		return row, err
	}
	row.Groups, err = readGroups(groups)
	return row, err
}

func (s *Store) ListOutposts() ([]Machine, error) {
	rows, err := s.home.db.Query(`SELECT id,name,transport,destination,COALESCE(host_key,''),COALESCE(daemon_id,''),COALESCE(home,''),COALESCE(platform,''),added_at,projects_directory,groups FROM machines WHERE transport != 'self' ORDER BY added_at,id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []Machine{}
	for rows.Next() {
		var row Machine
		var groups string
		if err := rows.Scan(&row.ID, &row.Name, &row.Transport, &row.Destination, &row.HostKey, &row.DaemonID, &row.Home, &row.Platform, &row.AddedAt, &row.ProjectsDirectory, &groups); err != nil {
			return nil, err
		}
		if row.Groups, err = readGroups(groups); err != nil {
			return nil, err
		}
		out = append(out, row)
	}
	return out, rows.Err()
}

func (s *Store) SetMachineGroups(id string, groups []string, facts ...BusEvent) error {
	encoded, err := json.Marshal(groups)
	if err != nil {
		return err
	}
	return s.updateOutpost(id, stepclock.Process().Wall(), facts, func(tx *sql.Tx) (sql.Result, error) {
		return tx.Exec(`UPDATE machines SET groups=? WHERE id=?`, string(encoded), id)
	})
}

func readGroups(text string) ([]string, error) {
	groups := []string{}
	if err := json.Unmarshal([]byte(text), &groups); err != nil {
		return nil, fmt.Errorf("read machine groups %q: %w", text, err)
	}
	return groups, nil
}

func (s *Store) PinOutpost(id, machineID, hostKey, daemonID string, facts ...BusEvent) (OutpostRekey, error) {
	now := stepclock.Process().Wall()
	if machineID == "" {
		machineID = id
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return OutpostRekey{}, err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`UPDATE machines SET id=?,host_key=?,daemon_id=?,paired_at=? WHERE id=? AND transport != 'self'`, machineID, hostKey, daemonID, now.UTC().Format(time.RFC3339Nano), id)
	if err := outpostWriteResult(id, result, err); err != nil {
		return OutpostRekey{}, err
	}
	var moved outpostRekeyTables
	if machineID != id {
		moved, err = rekeyOutpostReferences(tx, id, machineID, now.UTC().Format(sortableTimeFormat))
		if err != nil {
			return OutpostRekey{}, err
		}
	}
	if _, err := appendBusEventsWith(tx, facts, now); err != nil {
		return OutpostRekey{}, err
	}
	if err := tx.Commit(); err != nil {
		return OutpostRekey{}, err
	}
	if moved.Sessions && s.home.writes != nil {
		s.home.writes.sessions.Add(1)
	}
	if len(moved.DesktopProfiles) > 0 {
		s.profilesSeq++
	}
	if s.home.writes != nil {
		if moved.dispatchesTable != "" {
			s.home.writes.documents.reset(moved.dispatchesTable)
		}
		if moved.bedsTable != "" {
			s.home.writes.documents.reset(moved.bedsTable)
		}
	}
	if moved.Settings {
		if err := s.reloadSettingsLocked(); err != nil {
			return moved.OutpostRekey, err
		}
	}
	return moved.OutpostRekey, nil
}

func (s *Store) SetOutpostIdentity(id, home, projectsDirectory string, facts ...BusEvent) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	var currentHome, currentProjects string
	err = tx.QueryRow(`SELECT COALESCE(home,''), projects_directory FROM machines WHERE id=? AND transport != 'self'`, id).Scan(&currentHome, &currentProjects)
	if err == sql.ErrNoRows {
		return false, fmt.Errorf("outpost %q does not exist", id)
	}
	if err != nil {
		return false, err
	}
	nextHome := currentHome
	if home != "" {
		nextHome = home
	}
	if nextHome == currentHome && projectsDirectory == currentProjects {
		return false, nil
	}
	if _, err := tx.Exec(`UPDATE machines SET home=?, projects_directory=? WHERE id=? AND transport != 'self'`, nextHome, projectsDirectory, id); err != nil {
		return false, err
	}
	if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
		return false, err
	}
	if err := tx.Commit(); err != nil {
		return false, err
	}
	return true, nil
}

func (s *Store) SetOutpostProjectsDirectory(id, folder string, facts ...BusEvent) error {
	return s.updateOutpost(id, stepclock.Process().Wall(), facts, func(tx *sql.Tx) (sql.Result, error) {
		return tx.Exec(`UPDATE machines SET projects_directory=? WHERE id=? AND transport != 'self'`, folder, id)
	})
}

func (s *Store) SetOutpostPlatform(id, platform string) error {
	result, err := s.home.db.Exec(`UPDATE machines SET platform=? WHERE id=? AND transport != 'self'`, platform, id)
	return outpostWriteResult(id, result, err)
}

func (s *Store) ClearOutpostPins(id string, facts ...BusEvent) error {
	return s.updateOutpost(id, stepclock.Process().Wall(), facts, func(tx *sql.Tx) (sql.Result, error) {
		return tx.Exec(`UPDATE machines SET host_key=NULL,daemon_id=NULL,paired_at=NULL WHERE id=? AND transport != 'self'`, id)
	})
}

func (s *Store) DeleteOutpost(id string, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`DELETE FROM machines WHERE id=? AND transport != 'self'`, id)
	if err := outpostWriteResult(id, result, err); err != nil {
		return err
	}
	for _, table := range []string{"outpost_outbox", "file_activity", "recent_locations", "markdown_annotation_drafts", "repository_choices"} {
		if _, err := tx.Exec(`DELETE FROM `+table+` WHERE host=?`, id); err != nil {
			return err
		}
	}
	if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) updateOutpost(id string, now time.Time, facts []BusEvent, exec func(*sql.Tx) (sql.Result, error)) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	result, err := exec(tx)
	if err := outpostWriteResult(id, result, err); err != nil {
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, now); err != nil {
		return err
	}
	return tx.Commit()
}

func outpostWriteResult(id string, result sql.Result, err error) error {
	if err != nil {
		return err
	}
	n, err := result.RowsAffected()
	if err == nil && n == 0 {
		return fmt.Errorf("outpost %q does not exist", id)
	}
	return err
}
