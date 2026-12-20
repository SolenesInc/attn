package streamjson

import (
	"encoding/json"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
)

const (
	limitRejected       = "rejected"
	rateLimitReplyError = "rate_limit"
)

var limitAllows = map[string]bool{"allowed": true, "allowed_warning": true}

const usageLimit = "Usage limit"

var limitNames = map[string]string{
	"five_hour":                  "Five-hour limit",
	"seven_day":                  "Weekly limit",
	"seven_day_overage_included": "Weekly limit",
	"seven_day_opus":             "Weekly Opus limit",
	"seven_day_sonnet":           "Weekly Sonnet limit",
	"overage":                    "Extra usage limit",
}

type limit struct {
	Type     string `json:"type,omitzero"`
	ResetsAt int64  `json:"resets_at,omitzero"`
}

type limitInfo struct {
	Status         string   `json:"status"`
	ResetsAt       *float64 `json:"resetsAt"`
	RateLimitType  string   `json:"rateLimitType"`
	OverageStatus  string   `json:"overageStatus"`
	IsUsingOverage bool     `json:"isUsingOverage"`
	OverageInUse   bool     `json:"overageInUse"`
}

func (fx *effects) rateLimit(m claudesdk.Message) bool {
	if m.Kind() != "rate_limit_event" {
		return false
	}
	var event struct {
		Info limitInfo `json:"rate_limit_info"`
	}
	if json.Unmarshal(m.Raw, &event) == nil {
		fx.limited(event.Info)
	}
	return true
}

func (fx *effects) limitedReply(a claudesdk.Assistant) {
	var reply struct {
		Params struct {
			Info *limitInfo `json:"rate_limit_info"`
		} `json:"api_error_params"`
	}
	if a.Error == rateLimitReplyError && json.Unmarshal(a.Raw, &reply) == nil && reply.Params.Info != nil {
		fx.limited(*reply.Params.Info)
	}
}

// limited holds the limit a rejected status names until the run ends, unless overage lets the run go on, and lets it go
// at an allowed status for the same limit.
func (fx *effects) limited(info limitInfo) {
	switch {
	case info.Status == limitRejected && !limitAllows[info.OverageStatus] && !info.IsUsingOverage && !info.OverageInUse:
		held := limit{Type: info.RateLimitType}
		if info.ResetsAt != nil {
			held.ResetsAt = int64(*info.ResetsAt)
		}
		fx.s.Limit, fx.dirty = &held, true
	case limitAllows[info.Status] && fx.s.Limit != nil && fx.s.Limit.Type == info.RateLimitType:
		fx.s.Limit, fx.dirty = nil, true
	}
}

func (l *limit) reason(end *chatlog.End) {
	if l == nil || end.Outcome != chatlog.Failed {
		return
	}
	name := limitNames[l.Type]
	if name == "" {
		name = usageLimit
	}
	end.Reason, end.RateLimit = chatlog.ReasonRateLimited, &chatlog.RateLimit{Name: name, ResetsAt: l.ResetsAt}
}
