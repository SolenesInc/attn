package store

import (
	"database/sql"
	"errors"
)

func (m *MachineStore) SaveAdapterTerminal(terminal, owner string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	db := m.sql()
	if db == nil {
		return nil
	}
	_, err := db.Exec(`INSERT INTO adapter_terminals (terminal_id, owner) VALUES (?, ?) ON CONFLICT(terminal_id) DO UPDATE SET owner = excluded.owner`, terminal, owner)
	return err
}

func (m *MachineStore) DeleteAdapterTerminal(terminal string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	db := m.sql()
	if db == nil {
		return nil
	}
	_, err := db.Exec(`DELETE FROM adapter_terminals WHERE terminal_id = ?`, terminal)
	return err
}

func (m *MachineStore) AdapterTerminalOwner(terminal string) (string, bool, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	db := m.sql()
	if db == nil {
		return "", false, nil
	}
	var owner string
	err := db.QueryRow(`SELECT owner FROM adapter_terminals WHERE terminal_id = ?`, terminal).Scan(&owner)
	if errors.Is(err, sql.ErrNoRows) {
		return "", false, nil
	}
	return owner, err == nil, err
}

func (m *MachineStore) AdapterTerminals() (map[string]string, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	db := m.sql()
	if db == nil {
		return map[string]string{}, nil
	}
	rows, err := db.Query(`SELECT terminal_id, owner FROM adapter_terminals`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	owners := make(map[string]string)
	for rows.Next() {
		var terminal, owner string
		if err := rows.Scan(&terminal, &owner); err != nil {
			return nil, err
		}
		owners[terminal] = owner
	}
	return owners, rows.Err()
}

func (s *Store) SaveAdapterTerminal(terminal, owner string) error {
	return s.machine.SaveAdapterTerminal(terminal, owner)
}

func (s *Store) DeleteAdapterTerminal(terminal string) error {
	return s.machine.DeleteAdapterTerminal(terminal)
}

func (s *Store) AdapterTerminalOwner(terminal string) (string, bool, error) {
	return s.machine.AdapterTerminalOwner(terminal)
}

func (s *Store) AdapterTerminals() (map[string]string, error) {
	return s.machine.AdapterTerminals()
}
