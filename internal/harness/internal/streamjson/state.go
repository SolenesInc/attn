package streamjson

import (
	"bytes"
	"encoding/json"
	"fmt"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
)

const stateSchema = 1

type saved struct {
	Core         claudesdk.State
	Sent         int64
	SentInput    string
	Replied      bool
	Interrupted  bool
	Steering     []steering
	Compact      chatlog.CompactTrigger
	CompactInput string
	Model        model
	Switching    *model
	Stream       stream
	Tokens       tokens
	Limit        *limit
}

type model struct {
	ID     string `json:"id,omitzero"`
	Effort string `json:"effort,omitzero"`
}

type steering struct {
	Input string `json:"input"`
	UUID  string `json:"uuid"`
}

type savedJSON struct {
	Schema       int                    `json:"schema"`
	Core         json.RawMessage        `json:"core"`
	Sent         int64                  `json:"sent,omitzero"`
	SentInput    string                 `json:"sent_input,omitzero"`
	Replied      bool                   `json:"replied,omitzero"`
	Interrupted  bool                   `json:"interrupted,omitzero"`
	Steering     []steering             `json:"steering,omitempty"`
	Compact      chatlog.CompactTrigger `json:"compact,omitzero"`
	CompactInput string                 `json:"compact_input,omitzero"`
	Model        model                  `json:"model,omitzero"`
	Switching    *model                 `json:"switching,omitzero"`
	Stream       stream                 `json:"stream,omitzero"`
	Tokens       tokens                 `json:"tokens,omitzero"`
	Limit        *limit                 `json:"limit,omitzero"`
}

func (s saved) steeringInputs() []string {
	var inputs []string
	for _, sent := range s.Steering {
		inputs = append(inputs, sent.Input)
	}
	return inputs
}

func (s saved) encode() ([]byte, error) {
	return json.Marshal(savedJSON{Schema: stateSchema, Core: s.Core.Encode(), Sent: s.Sent, SentInput: s.SentInput, Replied: s.Replied, Interrupted: s.Interrupted, Steering: s.Steering, Compact: s.Compact, CompactInput: s.CompactInput, Model: s.Model, Switching: s.Switching, Stream: s.Stream, Tokens: s.Tokens, Limit: s.Limit})
}

func decodeSaved(b []byte) (saved, error) {
	dec := json.NewDecoder(bytes.NewReader(b))
	dec.DisallowUnknownFields()
	var j savedJSON
	if err := dec.Decode(&j); err != nil {
		return saved{}, fmt.Errorf("streamjson: read the chat's state: %w", err)
	}
	if j.Schema != stateSchema {
		return saved{}, fmt.Errorf("streamjson: the chat's state has schema %d, and this build reads %d", j.Schema, stateSchema)
	}
	core, err := claudesdk.DecodeState(j.Core)
	if err != nil {
		return saved{}, err
	}
	return saved{Core: core, Sent: j.Sent, SentInput: j.SentInput, Replied: j.Replied, Interrupted: j.Interrupted, Steering: j.Steering, Compact: j.Compact, CompactInput: j.CompactInput, Model: j.Model, Switching: j.Switching, Stream: j.Stream, Tokens: j.Tokens, Limit: j.Limit}, nil
}
