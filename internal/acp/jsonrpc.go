package acp

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
)

// ID is a JSON-RPC id as its sender wrote it: a number or a string. attn's own calls use numbers; agents use either
// (agy's are strings, Claude's numbers from 0).
type ID struct{ raw string }

func NumberID(n int64) ID { return ID{raw: strconv.FormatInt(n, 10)} }

// Number is the id's value when it is a whole number.
func (id ID) Number() (int64, bool) {
	n, err := strconv.ParseInt(id.raw, 10, 64)
	return n, err == nil
}

func (id ID) String() string { return id.raw }

func (id ID) MarshalJSON() ([]byte, error) {
	if id.raw == "" {
		return nil, errors.New("acp: empty id")
	}
	return []byte(id.raw), nil
}

func (id *ID) UnmarshalJSON(data []byte) error {
	data = bytes.TrimSpace(data)
	var s string
	var n json.Number
	if json.Unmarshal(data, &s) != nil && json.Unmarshal(data, &n) != nil {
		return fmt.Errorf("acp: id %s is neither a number nor a string", data)
	}
	id.raw = string(data)
	return nil
}

// Message is one JSON-RPC 2.0 message: a request (Method and ID), a notification (Method only) or a response (ID
// with Result or Error).
type Message struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      *ID             `json:"id,omitempty"`
	Method  string          `json:"method,omitempty"`
	Params  json.RawMessage `json:"params,omitempty"`
	Result  json.RawMessage `json:"result,omitempty"`
	Error   *Error          `json:"error,omitempty"`
}

type Error struct {
	Code    int             `json:"code"`
	Message string          `json:"message"`
	Data    json.RawMessage `json:"data,omitempty"`
}

func (e *Error) Error() string { return fmt.Sprintf("acp: error %d: %s", e.Code, e.Message) }

func (m Message) IsRequest() bool      { return m.Method != "" && m.ID != nil }
func (m Message) IsNotification() bool { return m.Method != "" && m.ID == nil }
func (m Message) IsResponse() bool     { return m.Method == "" && m.ID != nil }

// ParseMessage reads one line of JSON-RPC. It keeps fields it does not know out of the way: an agent sends more
// than the schema has (F31).
func ParseMessage(line []byte) (Message, error) {
	var m Message
	if err := json.Unmarshal(line, &m); err != nil {
		return Message{}, fmt.Errorf("acp: %w", err)
	}
	if !m.IsRequest() && !m.IsNotification() && !m.IsResponse() {
		return Message{}, fmt.Errorf("acp: line is no request, notification or response: %.200s", line)
	}
	return m, nil
}

// DecodeParams decodes a request's or notification's params into T.
func DecodeParams[T any](m Message) (T, error) {
	var v T
	if len(m.Params) == 0 {
		return v, nil
	}
	err := json.Unmarshal(m.Params, &v)
	return v, err
}

// DecodeResult decodes a response's result into T, or returns its error.
func DecodeResult[T any](m Message) (T, error) {
	var v T
	if m.Error != nil {
		return v, m.Error
	}
	err := json.Unmarshal(m.Result, &v)
	return v, err
}

func request(id int64, method string, params any) (string, error) {
	return line(map[string]any{"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

func notification(method string, params any) (string, error) {
	return line(map[string]any{"jsonrpc": "2.0", "method": method, "params": params})
}

func result(id ID, value any) (string, error) {
	return line(map[string]any{"jsonrpc": "2.0", "id": id, "result": value})
}

func errorReply(id ID, code int, message string) (string, error) {
	return line(map[string]any{"jsonrpc": "2.0", "id": id, "error": Error{Code: code, Message: message}})
}

func line(v any) (string, error) {
	data, err := json.Marshal(v)
	if err != nil {
		return "", err
	}
	return string(data), nil
}
