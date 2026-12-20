package claudesdk

import (
	"bytes"
	"encoding/json"
)

type turnsState struct {
	Verbatim bool `json:"verbatim,omitzero"`
}

type UserMessage struct{ Raw json.RawMessage }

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

type StreamItemError struct{}

func (*StreamItemError) Error() string {
	return "claudesdk: a control_request cannot be sent as a prompt stream item"
}

func (*StreamItemError) Kind() ErrorKind { return ErrorKind{Name: typeErrorName} }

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

func (s *State) waitsForInitialize() bool {
	return (s.d.Startup || s.d.Control.Holds) && !s.d.Control.Answered || s.d.Lifecycle.Spare.holdsPrompt()
}

func oneLine(raw json.RawMessage) json.RawMessage {
	var b bytes.Buffer
	if json.Compact(&b, raw) != nil {
		return raw
	}
	return b.Bytes()
}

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
