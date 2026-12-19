package claudesdk

import "encoding/json"

type turnsState struct{}

// UserMessage is a user line as the CLI reads it: a streamed message as its caller built it, or a string prompt.
type UserMessage struct{ Raw json.RawMessage }

// StringPrompt is the user line the SDK writes for a string prompt.
func StringPrompt(text string) UserMessage {
	type block struct {
		Type string `json:"type"`
		Text string `json:"text"`
	}
	type message struct {
		Role    string  `json:"role"`
		Content []block `json:"content"`
	}
	line, _ := json.Marshal(struct {
		Type            string  `json:"type"`
		SessionID       string  `json:"session_id"`
		Message         message `json:"message"`
		ParentToolUseID *string `json:"parent_tool_use_id"`
	}{"user", "", message{"user", []block{{"text", text}}}, nil})
	return UserMessage{Raw: line}
}

func (s *State) send(ev Send, to Effects) {
	s.d.Frames.Prompted = true
	s.touch()
	if s.d.Startup && !s.d.Control.Answered {
		s.d.Held = append(s.d.Held, ev.Message.Raw)
		return
	}
	s.write(to, ev.Message.Raw)
}

func (s *State) endInput(to Effects) {
	s.d.InputEnded = true
	s.touch()
	s.mayCloseInput(to)
}
