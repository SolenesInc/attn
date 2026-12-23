package attnx

import (
	"encoding/json"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
)

const protocolVersion = 1

type modelRef struct {
	Provider string `json:"provider"`
	Model    string `json:"model"`
}

func (r modelRef) String() string { return r.Provider + "/" + r.Model }

func refOf(id string) (modelRef, bool) {
	provider, model, ok := strings.Cut(id, "/")
	return modelRef{Provider: provider, Model: model}, ok && provider != "" && model != ""
}

type setup struct {
	Cwd          string    `json:"cwd,omitempty"`
	Model        *modelRef `json:"model,omitempty"`
	Effort       string    `json:"effort,omitempty"`
	Instructions string    `json:"instructions,omitempty"`
	FreeTools    []string  `json:"freeTools"`
}

type part struct {
	Type     string `json:"type"`
	Text     string `json:"text,omitempty"`
	Data     string `json:"data,omitempty"`
	MimeType string `json:"mimeType,omitempty"`
}

type mode string

const (
	steers   mode = "steer"
	followUp mode = "followUp"
)

type decision struct {
	Decision string `json:"decision"`
	Words    string `json:"words,omitempty"`
}

type command interface{ tag() string }

type open struct {
	Protocol int   `json:"protocol"`
	After    int64 `json:"after,omitempty"`
	Setup    setup `json:"setup"`
}

type configure struct {
	Setup setup `json:"setup"`
}

type submit struct {
	Request string `json:"request"`
	Content []part `json:"content"`
	Mode    mode   `json:"mode"`
}

type decide struct {
	Call string `json:"call"`
	decision
}

type withdraw struct {
	Request string `json:"request"`
}

type compact struct {
	Request string `json:"request"`
}

type stop struct{}

func (open) tag() string      { return "open" }
func (configure) tag() string { return "configure" }
func (submit) tag() string    { return "submit" }
func (decide) tag() string    { return "decide" }
func (withdraw) tag() string  { return "withdraw" }
func (compact) tag() string   { return "compact" }
func (stop) tag() string      { return "stop" }

func encode(c command) []byte {
	fields, err := json.Marshal(c)
	if err != nil {
		panic(fmt.Sprintf("attnx: encode %s: %v", c.tag(), err))
	}
	line := fmt.Appendf(nil, `{"type":%q`, c.tag())
	if string(fields) != "{}" {
		line = append(line, ',')
	}
	return append(line, fields[1:]...)
}

type message struct {
	Type string `json:"type"`

	Protocol int     `json:"protocol"`
	Models   []offer `json:"models"`

	ID   string `json:"id"`
	Item item   `json:"item"`
	At   int    `json:"at"`
	Text string `json:"text"`

	Answer int64 `json:"answer"`
	Texts  int   `json:"texts"`

	After int64 `json:"after"`

	Working bool   `json:"working"`
	Retry   *retry `json:"retry"`

	Request string `json:"request"`
	Status  string `json:"status"`
	Entry   int64  `json:"entry"`

	Calls []string `json:"calls"`

	Server string `json:"server"`
	Why    string `json:"why"`

	Event event `json:"event"`
}

type event struct {
	Event            string `json:"event"`
	Provider         string `json:"provider"`
	Model            string `json:"model"`
	Attempt          int    `json:"attempt"`
	End              string `json:"end"`
	Milliseconds     int64  `json:"milliseconds"`
	FirstPieceMillis *int64 `json:"firstPieceMilliseconds"`
	Usage            usage  `json:"usage"`
}

type offer struct {
	Provider      string   `json:"provider"`
	ID            string   `json:"id"`
	Name          string   `json:"name"`
	ContextWindow int64    `json:"contextWindow"`
	Efforts       []string `json:"efforts"`
}

func (o offer) ref() modelRef { return modelRef{Provider: o.Provider, Model: o.ID} }

type retry struct {
	At    int64  `json:"at"`
	Error string `json:"error"`
}

type item struct {
	Kind string `json:"kind"`
	Text string `json:"text"`

	Request string `json:"request"`
	Call    string `json:"call"`
	By      string `json:"by"`

	Tool      string          `json:"tool"`
	Arguments json.RawMessage `json:"arguments"`
	Status    string          `json:"status"`
	End       string          `json:"end"`
	Details   struct {
		Patch string `json:"patch"`
	} `json:"details"`

	Detail  string `json:"detail"`
	Usage   usage  `json:"usage"`
	Context usage  `json:"context"`

	Reason string `json:"reason"`
	Before int64  `json:"before"`
	After  int64  `json:"after"`
	Why    string `json:"why"`
}

type usage struct {
	Input      int64 `json:"input"`
	Output     int64 `json:"output"`
	CacheRead  int64 `json:"cacheRead"`
	CacheWrite int64 `json:"cacheWrite"`
}

func (e event) modelCall() harness.ModelCall {
	call := harness.ModelCall{
		Provider: e.Provider, Model: e.Model, Attempt: e.Attempt, Answered: e.End == answered,
		Took: time.Duration(e.Milliseconds) * time.Millisecond,
		Usage: sessioncost.Usage{
			InputTokens: e.Usage.Input, OutputTokens: e.Usage.Output,
			CacheReadInputTokens: e.Usage.CacheRead, CacheWrite5mInputTokens: e.Usage.CacheWrite,
		},
	}
	if first := e.FirstPieceMillis; first != nil {
		call.FirstToken = protocol.Ptr(time.Duration(*first) * time.Millisecond)
	}
	return call
}

func (u usage) total() int64 { return u.Input + u.Output + u.CacheRead + u.CacheWrite }
