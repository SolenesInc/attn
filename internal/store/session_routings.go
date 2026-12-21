package store

import "github.com/victorarias/attn/internal/protocol"

func (s *Store) SetSessionRouting(session protocol.SessionID, routing string) error {
	if routing == "" {
		_, err := s.home.db.Exec(`DELETE FROM session_routings WHERE session_id=?`, session)
		return err
	}
	_, err := s.home.db.Exec(`INSERT INTO session_routings (session_id, routing) VALUES (?, ?) ON CONFLICT(session_id) DO UPDATE SET routing = excluded.routing`, session, routing)
	return err
}

func (s *Store) SessionRoutings() (map[protocol.SessionID]string, error) {
	rows, err := s.home.db.Query(`SELECT session_id, routing FROM session_routings`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	routings := map[protocol.SessionID]string{}
	for rows.Next() {
		var session protocol.SessionID
		var routing string
		if err := rows.Scan(&session, &routing); err != nil {
			return nil, err
		}
		routings[session] = routing
	}
	return routings, rows.Err()
}
