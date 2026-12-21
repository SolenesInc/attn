package store

import (
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

const beforeSigmaSessionsAreChats = 1795997136682221 - 1

func TestUpgradeTurnsEverySigmaSessionsPanesIntoChatsAndLetsGoOfItsTerminals(t *testing.T) {
	path := filepath.Join(t.TempDir(), "attn.db")
	s, err := newStoreAtVersion(path, beforeSigmaSessionsAreChats)
	if err != nil {
		t.Fatal(err)
	}
	self := s.MachineID()
	for _, statement := range []string{
		`INSERT INTO sessions(id,user_label,directory,agent,lifetime,host) VALUES('sigma-tui','s','/shop','sigma','server','` + self + `'),('sigma-alone','a','/shop','sigma','terminal','` + self + `'),('codex-tui','c','/shop','codex','server','` + self + `')`,
		`UPDATE sessions SET resume_session_id = 'resumed' WHERE id = 'sigma-alone'`,
		`INSERT INTO session_runtime(session_id,pending_conversations) VALUES('sigma-tui','[{"terminal":"t-sigma-2"}]'),('sigma-alone',''),('codex-tui','[{"terminal":"t-codex"}]')`,
		`INSERT INTO desktops(id,profile_id,order_key,created_at,updated_at) VALUES('d1','p','a','t','t')`,
		`INSERT INTO desktop_panes(pane_id,desktop_id,kind,session_id,created_at,updated_at,runtime_id) VALUES('pane-sigma','d1','agent','sigma-tui','t','t','t-sigma'),('pane-sigma-2','d1','agent','sigma-tui','t','t','t-sigma-2'),('pane-alone','d1','agent','sigma-alone','t','t','t-alone'),('pane-codex','d1','agent','codex-tui','t','t','t-codex')`,
		`INSERT INTO terminal_bindings(terminal_id,session_id) VALUES('t-sigma','sigma-tui'),('t-sigma-2','sigma-tui'),('t-alone','sigma-alone'),('t-codex','codex-tui')`,
		`INSERT INTO terminal_views(terminal_id,link,profile_id,created_at) VALUES('t-sigma','{}','p','t'),('t-codex','{}','p','t')`,
	} {
		if _, err := s.home.db.Exec(statement); err != nil {
			t.Fatalf("%s: %v", statement, err)
		}
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}

	s, err = NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	panes := map[string][2]string{}
	rows, err := s.home.db.Query(`SELECT pane_id, kind, runtime_id FROM desktop_panes`)
	if err != nil {
		t.Fatal(err)
	}
	for rows.Next() {
		var id, kind, runtime string
		if err := rows.Scan(&id, &kind, &runtime); err != nil {
			t.Fatal(err)
		}
		panes[id] = [2]string{kind, runtime}
	}
	rows.Close()
	for id, want := range map[string][2]string{
		"pane-sigma":   {"chat", ""},
		"pane-sigma-2": {"chat", ""},
		"pane-alone":   {"chat", ""},
		"pane-codex":   {"agent", "t-codex"},
	} {
		if panes[id] != want {
			t.Errorf("pane %s upgraded to kind and terminal %q, want %q", id, panes[id], want)
		}
	}
	var bindings, views []string
	for query, into := range map[string]*[]string{`SELECT terminal_id FROM terminal_bindings`: &bindings, `SELECT terminal_id FROM terminal_views`: &views} {
		rows, err := s.home.db.Query(query)
		if err != nil {
			t.Fatal(err)
		}
		for rows.Next() {
			var id string
			if err := rows.Scan(&id); err != nil {
				t.Fatal(err)
			}
			*into = append(*into, id)
		}
		rows.Close()
	}
	if len(bindings) != 1 || bindings[0] != "t-codex" || len(views) != 1 || views[0] != "t-codex" {
		t.Errorf("upgrade kept terminal bindings %v and views %v, want only Codex's t-codex", bindings, views)
	}
	for _, id := range []protocol.SessionID{"sigma-tui", "sigma-alone"} {
		if _, kind, lifetime := s.SessionLifetime(id); kind != protocol.SessionKindTerminal || lifetime != harness.InServer {
			t.Errorf("session %s upgraded to a %s session with lifetime %q, want a terminal session, as no harness runs sigma, with the server's", id, kind, lifetime)
		}
	}
	for id, want := range map[protocol.SessionID]string{"sigma-tui": "t-sigma", "sigma-alone": "resumed"} {
		if got := s.GetSessionConversation(id).NativeID; got != want {
			t.Errorf("session %s's conversation upgraded to %q, want %q, which its terminal launch named", id, got, want)
		}
	}
	pending := s.PendingSessionConversations()
	if pending["sigma-tui"] != "" || pending["codex-tui"] == "" {
		t.Errorf("upgrade left pending conversations %v, want Sigma's gone and Codex's kept", pending)
	}
}
