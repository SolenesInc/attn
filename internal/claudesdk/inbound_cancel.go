package claudesdk

import "encoding/json"

// onControlCancelRequest withdraws the CLI's own request a control_cancel_request names: the callback answering it
// is told to stop, and whatever it still answers is written, as the SDK writes it. A cancel for no open ask does
// nothing.
func onControlCancelRequest(s *State, m Message, to Effects) {
	var frame struct {
		RequestID string `json:"request_id"`
	}
	if json.Unmarshal(m.Raw, &frame) != nil || !s.asking(frame.RequestID) {
		return
	}
	to.Cancel(Cancel{ID: frame.RequestID})
}

// asking says the CLI's request id is still waiting for its answer. The SDK ignores a request that reuses such an
// id: no callback runs and nothing is written.
func (s *State) asking(id string) bool {
	for _, a := range s.d.Asks {
		if a.ID == id {
			return true
		}
	}
	return false
}
