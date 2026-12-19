package fakeclaudeapi

import (
	"encoding/json"
	"fmt"
	"net/http"
)

const ControlPath = "/control"

// Control is the body of POST /control; each field present changes the model.
type Control struct {
	ContextTokens *int    `json:"context_tokens"`
	Compact       *string `json:"compact"`
	Release       *string `json:"release"`
}

func (m *Model) control(w http.ResponseWriter, r *http.Request) {
	if r.Method == http.MethodPost {
		var change Control
		if err := json.NewDecoder(r.Body).Decode(&change); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		if change.Compact != nil && *change.Compact != "ok" && *change.Compact != "hold" && *change.Compact != "fail" {
			http.Error(w, fmt.Sprintf("compact is %q; it must be ok, hold or fail", *change.Compact), http.StatusBadRequest)
			return
		}
		if change.Release != nil {
			if err := m.Release(*change.Release); err != nil {
				http.Error(w, err.Error(), http.StatusBadRequest)
				return
			}
		}
		if change.ContextTokens != nil {
			m.SetContextTokens(*change.ContextTokens)
		}
		if change.Compact != nil {
			m.mu.Lock()
			release := m.heldCompacts
			m.heldCompacts = nil
			m.mu.Unlock()
			if release != nil {
				release()
			}
			if *change.Compact == "hold" {
				release := m.HoldCompacts()
				m.mu.Lock()
				m.heldCompacts = release
				m.mu.Unlock()
			}
			m.BreakCompacts(*change.Compact == "fail")
		}
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(map[string]any{"compacts": m.CompactCount(), "prompts": m.Prompts()})
}
