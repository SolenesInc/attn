package attnx

import (
	"encoding/json"
	"fmt"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/protocol"
)

type saved struct {
	Session  string     `json:"session"`
	Keys     []string   `json:"keys,omitzero"`
	Release  string     `json:"release,omitzero"`
	Dir      string     `json:"dir,omitzero"`
	Opened   bool       `json:"opened,omitzero"`
	Refused  bool       `json:"refused,omitzero"`
	Sending  []sending  `json:"sending,omitzero"`
	Steering []steering `json:"steering,omitzero"`
	Stopping bool       `json:"stopping,omitzero"`
	Answer   int64      `json:"answer,omitzero"`
	Said     []said     `json:"said,omitzero"`
	Ended    int64      `json:"ended,omitzero"`
	Retried  bool       `json:"retried,omitzero"`
	Cut      int        `json:"cut,omitzero"`

	Background []chatlog.BackgroundTask `json:"background,omitzero"`
}

type sending struct {
	Request  string                 `json:"request"`
	Text     string                 `json:"text"`
	Pictures []protocol.ChatPicture `json:"pictures,omitzero"`
	Mode     mode                   `json:"mode"`
	Compacts bool                   `json:"compacts,omitzero"`
	Taken    bool                   `json:"taken,omitzero"`
}

type steering struct {
	Input   string `json:"input"`
	Request string `json:"request"`
}

type said struct {
	Entry string       `json:"entry"`
	Kind  chatlog.Kind `json:"kind"`
	At    int64        `json:"at,omitzero"`
	Blank bool         `json:"blank,omitzero"`
}

func decodeSaved(raw []byte) (saved, error) {
	var s saved
	if len(raw) == 0 {
		return s, nil
	}
	if err := json.Unmarshal(raw, &s); err != nil {
		return s, fmt.Errorf("read the chat's state: %w", err)
	}
	return s, nil
}

func (s saved) encode() ([]byte, error) { return json.Marshal(s) }

func (s saved) steeringInputs() []string {
	inputs := make([]string, len(s.Steering))
	for i, in := range s.Steering {
		inputs[i] = in.Input
	}
	return inputs
}

type config struct {
	StopOnOpen bool              `json:"stopOnOpen,omitzero"`
	After      int64             `json:"after,omitzero"`
	Models     []offered         `json:"models,omitzero"`
	Problems   map[string]string `json:"problems,omitzero"`
}

type offered struct {
	ID     string `json:"id"`
	Window int64  `json:"window"`
}

func configOf(raw string) config {
	var c config
	_ = json.Unmarshal([]byte(raw), &c)
	return c
}

func (c config) ids() []string {
	var ids []string
	for _, m := range c.Models {
		ids = append(ids, m.ID)
	}
	return ids
}

func (c config) window(model string) int64 {
	for _, m := range c.Models {
		if m.ID == model {
			return m.Window
		}
	}
	return 0
}
