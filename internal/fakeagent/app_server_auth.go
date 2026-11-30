package fakeagent

import (
	"encoding/json"

	"github.com/google/uuid"
)

type authWatcher struct {
	conn *appServerConn
	id   uint64
}

func (s *appServer) handleAuth(c *appServerConn, id uint64, method string, raw json.RawMessage) (any, string, bool) {
	var p struct {
		Provider string `json:"provider"`
		Flow     string `json:"flow"`
		Response struct {
			Tag     string `json:"_tag"`
			Success bool   `json:"success"`
		} `json:"response"`
	}
	_ = json.Unmarshal(raw, &p)
	s.mu.Lock()
	defer s.mu.Unlock()
	switch method {
	case "auth/watch":
		s.authWatchers = append(s.authWatchers, authWatcher{conn: c, id: id})
		states := []any{}
		for _, state := range s.auth {
			states = append(states, state)
		}
		c.send(map[string]any{"jsonrpc": "2.0", "chunk": true, "id": id, "result": states})
		return nil, "", true
	case "auth/start":
		provider := s.providerLocked(p.Provider)
		switch {
		case provider == nil:
			return nil, "UnknownProvider", true
		case len(provider.SignIn) == 0:
			return nil, "CannotSignIn", true
		}
		if state, running := s.auth[p.Provider]; running && !authEnded(state["phase"]) {
			return state, "", true
		}
		return s.authChangedLocked(map[string]any{"provider": p.Provider, "flow": uuid.NewString(), "phase": "waiting", "interaction": map[string]any{"_tag": "terminal", "command": []string{p.Provider, "auth", "login"}, "env": map[string]string{}}}), "", true
	case "auth/respond", "auth/cancel":
		state, running := s.auth[p.Provider]
		if !running || state["flow"] != p.Flow || authEnded(state["phase"]) {
			return map[string]any{"accepted": false}, "", true
		}
		ended := map[string]any{"provider": p.Provider, "flow": p.Flow, "phase": "cancelled"}
		if method == "auth/respond" {
			ended["phase"] = "failed"
			if p.Response.Tag == "terminal_exited" && p.Response.Success {
				provider := s.providerLocked(p.Provider)
				provider.Status = "ready"
				ended["phase"], ended["message"] = "succeeded", provider.Account
				if s.healthRead != nil {
					s.healthRead[p.Provider] = "ready"
				}
			}
		}
		s.authChangedLocked(ended)
		return map[string]any{"accepted": true}, "", true
	case "auth/logout":
		provider := s.providerLocked(p.Provider)
		if provider == nil {
			return nil, "UnknownProvider", true
		}
		provider.Status = "signed_out"
		if s.healthRead != nil {
			s.healthRead[p.Provider] = "signed_out"
		}
		s.authChangedLocked(map[string]any{"provider": p.Provider, "flow": uuid.NewString(), "phase": "signed_out"})
		return s.snapshotLocked(*provider), "", true
	}
	return nil, "", false
}

func authEnded(phase any) bool {
	return phase != "starting" && phase != "waiting" && phase != "verifying"
}

func (s *appServer) authChangedLocked(state map[string]any) map[string]any {
	if s.auth == nil {
		s.auth = map[string]map[string]any{}
	}
	s.auth[state["provider"].(string)] = state
	for _, w := range s.authWatchers {
		w.conn.send(map[string]any{"jsonrpc": "2.0", "chunk": true, "id": w.id, "result": []any{state}})
	}
	return state
}

func (s *appServer) unwatchAuthLocked(c *appServerConn, id *uint64) {
	kept := s.authWatchers[:0]
	for _, w := range s.authWatchers {
		if w.conn != c || (id != nil && w.id != *id) {
			kept = append(kept, w)
		}
	}
	s.authWatchers = kept
}

func (s *appServer) snapshotLocked(p ServerProvider) map[string]any {
	health := map[string]any{"status": s.healthRead[p.ID], "checkedAt": 0}
	if s.healthRead == nil {
		health["status"] = p.Status
	}
	if health["status"] == "ready" && p.Account != "" {
		health["account"] = p.Account
	}
	signIn := append([]string{}, p.SignIn...)
	snapshot := map[string]any{"id": p.ID, "driver": p.ID, "signIn": signIn, "health": health}
	if p.Ephemeral != nil {
		snapshot["ephemeral"] = *p.Ephemeral
	}
	return snapshot
}
