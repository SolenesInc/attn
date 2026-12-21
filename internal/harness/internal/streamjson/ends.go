package streamjson

import (
	"encoding/json"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
)

type result struct {
	Subtype        string                `json:"subtype"`
	IsError        bool                  `json:"is_error"`
	TerminalReason string                `json:"terminal_reason"`
	Errors         []string              `json:"errors"`
	Result         string                `json:"result"`
	APIErrorStatus *int                  `json:"api_error_status"`
	TotalCostUSD   *float64              `json:"total_cost_usd"`
	Usage          *tokens               `json:"usage"`
	ModelUsage     map[string]modelUsage `json:"modelUsage"`
}

type modelUsage struct {
	ContextWindow int64 `json:"contextWindow"`
}

type cacheCreation struct {
	Ephemeral5m int64 `json:"ephemeral_5m_input_tokens,omitzero"`
	Ephemeral1h int64 `json:"ephemeral_1h_input_tokens,omitzero"`
}

func (c cacheCreation) lifetime() time.Duration {
	switch {
	case c.Ephemeral1h > 0:
		return time.Hour
	case c.Ephemeral5m > 0:
		return 5 * time.Minute
	}
	return 0
}

type tokens struct {
	Input         int64         `json:"input_tokens,omitzero"`
	Output        int64         `json:"output_tokens,omitzero"`
	CachedRead    int64         `json:"cache_read_input_tokens,omitzero"`
	CachedWrite   int64         `json:"cache_creation_input_tokens,omitzero"`
	CacheCreation cacheCreation `json:"cache_creation,omitzero"`
	At            int64         `json:"at,omitzero"`
}

func (t tokens) total() int64 { return t.Input + t.Output + t.CachedRead + t.CachedWrite }

type tokenDelta struct {
	Input       *int64 `json:"input_tokens"`
	Output      *int64 `json:"output_tokens"`
	CachedRead  *int64 `json:"cache_read_input_tokens"`
	CachedWrite *int64 `json:"cache_creation_input_tokens"`
}

func (d tokenDelta) onto(t tokens) tokens {
	for _, f := range []struct {
		from *int64
		to   *int64
	}{{d.Input, &t.Input}, {d.Output, &t.Output}, {d.CachedRead, &t.CachedRead}, {d.CachedWrite, &t.CachedWrite}} {
		if f.from != nil {
			*f.to = *f.from
		}
	}
	return t
}

const signedOutStatus = 401

func (fx *effects) resultEnd(raw json.RawMessage, lastCall tokens) chatlog.End {
	var r result
	if err := json.Unmarshal(raw, &r); err != nil {
		return chatlog.End{Outcome: chatlog.Failed, Message: "Claude Code ended the run with a result attn cannot read: " + err.Error()}
	}
	end := chatlog.End{StopReason: r.TerminalReason}
	switch {
	case fx.m.turn.Stopped && isAborted(r.TerminalReason):
		end.Outcome = chatlog.Interrupted
	case !r.IsError && r.Subtype == "success":
		end.Outcome = chatlog.Answered
	default:
		end.Outcome, end.Message = chatlog.Failed, failure(r)
		if r.APIErrorStatus != nil && *r.APIErrorStatus == signedOutStatus {
			end.Reason = chatlog.ReasonSignedOut
		}
	}
	if u := r.Usage; u != nil {
		end.Usage = &chatlog.Usage{Input: u.Input, Output: u.Output, CachedRead: u.CachedRead, CachedWrite: u.CachedWrite}
	}
	if r.TotalCostUSD != nil {
		end.Cost = &chatlog.Cost{Amount: *r.TotalCostUSD, Currency: "USD"}
	}
	end.Model = configOf(fx.st.Head.AgentConfig).Model
	if len(r.ModelUsage) == 1 {
		for model := range r.ModelUsage {
			end.Model = model
		}
	}
	if used, size := lastCall.total(), r.ModelUsage[end.Model].ContextWindow; used > 0 && size > 0 {
		end.Context = &chatlog.Context{Used: used, Size: size}
	}
	if ttl := lastCall.CacheCreation.lifetime(); ttl > 0 && lastCall.At > 0 {
		end.CacheExpiresAt = lastCall.At + ttl.Milliseconds()
	}
	return end
}

func isAborted(terminalReason string) bool {
	rest, ok := strings.CutPrefix(terminalReason, "aborted_")
	return ok && rest != ""
}

func failure(r result) string {
	switch {
	case len(r.Errors) > 0:
		return "Claude Code ended the run: " + r.Errors[0]
	case r.IsError && r.Result != "":
		return "Claude Code ended the run: " + r.Result
	case r.TerminalReason != "":
		return "Claude Code ended the run: " + r.TerminalReason
	}
	return "Claude Code ended the run: " + r.Subtype
}
