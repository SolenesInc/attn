package store

import (
	"database/sql"
	"encoding/json"
	"fmt"

	"github.com/victorarias/attn/internal/protocol"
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

func readGroups(text string) ([]string, error) {
	groups := []string{}
	if err := json.Unmarshal([]byte(text), &groups); err != nil {
		return nil, fmt.Errorf("read machine groups %q: %w", text, err)
	}
	return groups, nil
}
