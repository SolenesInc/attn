package claudesdk

import "encoding/json"

func onControlCancelRequest(s *State, m Message, to Effects) {
	var frame struct {
		RequestID string `json:"request_id"`
	}
	if json.Unmarshal(m.Raw, &frame) != nil || !s.asking(frame.RequestID) {
		return
	}
	to.Cancel(Cancel{ID: frame.RequestID})
}

func (s *State) asking(id string) bool {
	for _, a := range s.d.Asks {
		if a.ID == id {
			return true
		}
	}
	return false
}
