package claudesdk

import (
	"bytes"
	"encoding/json"
)

type turnsState struct {
	Verbatim bool `json:"verbatim,omitzero"`
}

// UserMessage is a user line as the CLI reads it: a streamed message as its caller built it, with its uuid,
// priority, shouldQuery and client_composed unchanged, or a string prompt.
type UserMessage struct{ Raw json.RawMessage }

// StringPrompt is the user line the SDK writes for a string prompt: content as one text block, an empty session_id,
// and no uuid (turns/text-reply).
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

// StreamItemError is the TypeError the SDK throws for a control_request item in a prompt stream, which ends the
// query, or in streamInput, which rejects only that call (turns/control-item-in-prompt-stream,
// turns/control-item-in-stream-input).
type StreamItemError struct{}

func (*StreamItemError) Error() string {
	return "claudesdk: a control_request cannot be sent as a prompt stream item"
}

func (*StreamItemError) Kind() ErrorKind { return ErrorKind{Name: typeErrorName} }

// CheckStreamItem says how the SDK takes an item of a prompt stream or of streamInput: a control_request item is
// refused with a StreamItemError, an update_environment_variables item is skipped
// (turns/update-environment-variables-item), and any other item is written as it is, an assistant or a
// system/compact_boundary item too (turns/assistant-items-in-prompt-stream).
func CheckStreamItem(m UserMessage) (write bool, err error) {
	var item struct {
		Type string `json:"type"`
	}
	_ = json.Unmarshal(m.Raw, &item)
	switch item.Type {
	case "control_request":
		return false, &StreamItemError{}
	case "update_environment_variables":
		return false, nil
	}
	return true, nil
}

func (s *State) send(ev Send, to Effects) {
	switch write, err := CheckStreamItem(ev.Message); {
	case err != nil:
		s.refuse(err, false, nil, to)
		return
	case !write:
		return
	}
	s.d.Frames.Prompted = true
	s.touch()
	line := oneLine(ev.Message.Raw)
	if s.d.Turns.Verbatim {
		line = clientComposed(line)
	}
	if s.waitsForInitialize() {
		s.d.Held = append(s.d.Held, line)
		return
	}
	s.write(to, line)
}

// waitsForInitialize says a line goes out only once the CLI answers initialize: under startup(), and when the
// initialize request holds what follows.
func (s *State) waitsForInitialize() bool {
	return (s.d.Startup || s.d.Control.Holds) && !s.d.Control.Answered
}

// oneLine is a message as the SDK writes it, as JSON.stringify does: compact, on one line. A message that is not
// JSON goes out as it is.
func oneLine(raw json.RawMessage) json.RawMessage {
	var b bytes.Buffer
	if json.Compact(&b, raw) != nil {
		return raw
	}
	return b.Bytes()
}

// clientComposed sets client_composed to true on a user line, as verbatimPrompts does for every message with no
// per-message opt-out (turns/verbatim-prompts). A line that is not a JSON object goes out as it is.
func clientComposed(line json.RawMessage) json.RawMessage {
	var fields Record[json.RawMessage]
	if json.Unmarshal(line, &fields) != nil {
		return line
	}
	set := false
	for i := range fields {
		if fields[i].Key == "client_composed" {
			fields[i].Value, set = json.RawMessage("true"), true
		}
	}
	if !set {
		fields = append(fields, Field[json.RawMessage]{Key: "client_composed", Value: json.RawMessage("true")})
	}
	var b bytes.Buffer
	b.WriteByte('{')
	for i, f := range fields {
		if i > 0 {
			b.WriteByte(',')
		}
		key, _ := json.Marshal(f.Key)
		b.Write(key)
		b.WriteByte(':')
		b.Write(f.Value)
	}
	b.WriteByte('}')
	return oneLine(b.Bytes())
}

func (s *State) endInput(to Effects) {
	s.d.InputEnded = true
	s.touch()
	s.mayCloseInput(to)
}
