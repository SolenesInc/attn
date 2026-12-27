package sessioncost

import (
	"math"
	"strings"
)

const (
	SessionCostPricePrefix    = "session_cost.price."
	SessionCostBilledAsPrefix = "session_cost.billed_as."
)

const (
	PurposeAgent = "agent"
)

type Usage struct {
	InputTokens                  int64   `json:"input_tokens"`
	OutputTokens                 int64   `json:"output_tokens"`
	CacheReadInputTokens         int64   `json:"cache_read_input_tokens"`
	CacheWrite5mInputTokens      int64   `json:"cache_write_5m_input_tokens"`
	CacheWrite1hInputTokens      int64   `json:"cache_write_1h_input_tokens"`
	UnclassifiedCacheWriteTokens int64   `json:"unclassified_cache_write_tokens"`
	ReportedCostUSD              float64 `json:"reported_cost_usd,omitempty"`
}

func (u Usage) HasUsage() bool {
	return u.valid() && u.hasUsage()
}

func (u Usage) Add(other Usage) Usage {
	if !u.valid() || !other.valid() {
		return invalidUsage()
	}
	next, ok := addUsage(u, other)
	if !ok {
		return invalidUsage()
	}
	return next
}

func (u Usage) Subtract(other Usage) Usage {
	if !u.valid() || !other.valid() ||
		other.InputTokens > u.InputTokens ||
		other.OutputTokens > u.OutputTokens ||
		other.CacheReadInputTokens > u.CacheReadInputTokens ||
		other.CacheWrite5mInputTokens > u.CacheWrite5mInputTokens ||
		other.CacheWrite1hInputTokens > u.CacheWrite1hInputTokens ||
		other.UnclassifiedCacheWriteTokens > u.UnclassifiedCacheWriteTokens ||
		other.ReportedCostUSD > u.ReportedCostUSD {
		return invalidUsage()
	}
	return Usage{
		InputTokens:                  u.InputTokens - other.InputTokens,
		OutputTokens:                 u.OutputTokens - other.OutputTokens,
		CacheReadInputTokens:         u.CacheReadInputTokens - other.CacheReadInputTokens,
		CacheWrite5mInputTokens:      u.CacheWrite5mInputTokens - other.CacheWrite5mInputTokens,
		CacheWrite1hInputTokens:      u.CacheWrite1hInputTokens - other.CacheWrite1hInputTokens,
		UnclassifiedCacheWriteTokens: u.UnclassifiedCacheWriteTokens - other.UnclassifiedCacheWriteTokens,
		ReportedCostUSD:              u.ReportedCostUSD - other.ReportedCostUSD,
	}
}

type LedgerKey struct {
	Model       string
	Purpose     string
	LongContext bool
	FastMode    bool
}

const longContextKeySuffix = "|long-context"
const fastModeKeySuffix = "|fast"

func NewLedgerKey(model, purpose string) LedgerKey {
	purpose = strings.TrimSpace(purpose)
	if purpose == "" {
		purpose = PurposeAgent
	}
	return LedgerKey{Model: strings.TrimSpace(model), Purpose: purpose}
}

func (k LedgerKey) normalized() LedgerKey {
	normalized := NewLedgerKey(k.Model, k.Purpose)
	normalized.LongContext = k.LongContext
	normalized.FastMode = k.FastMode
	return normalized
}

func (k LedgerKey) MarshalText() ([]byte, error) {
	normalized := k.normalized()
	text := normalized.Purpose + "|" + normalized.Model
	if normalized.LongContext {
		text += longContextKeySuffix
	}
	if normalized.FastMode {
		text += fastModeKeySuffix
	}
	return []byte(text), nil
}

func (k *LedgerKey) UnmarshalText(text []byte) error {
	raw, fastMode := strings.CutSuffix(string(text), fastModeKeySuffix)
	raw, longContext := strings.CutSuffix(raw, longContextKeySuffix)
	purpose, model, found := strings.Cut(raw, "|")
	if !found {
		*k = NewLedgerKey(raw, PurposeAgent)
	} else {
		*k = NewLedgerKey(model, purpose)
	}
	k.LongContext = longContext
	k.FastMode = fastMode
	return nil
}

type Ledger map[LedgerKey]Usage

func (u Usage) hasUsage() bool {
	return u.InputTokens > 0 ||
		u.OutputTokens > 0 ||
		u.CacheReadInputTokens > 0 ||
		u.CacheWrite5mInputTokens > 0 ||
		u.CacheWrite1hInputTokens > 0 ||
		u.UnclassifiedCacheWriteTokens > 0
}

func (u Usage) valid() bool {
	return u.InputTokens >= 0 &&
		u.OutputTokens >= 0 &&
		u.CacheReadInputTokens >= 0 &&
		u.CacheWrite5mInputTokens >= 0 &&
		u.CacheWrite1hInputTokens >= 0 &&
		u.UnclassifiedCacheWriteTokens >= 0 &&
		u.ReportedCostUSD >= 0 &&
		!math.IsNaN(u.ReportedCostUSD) &&
		!math.IsInf(u.ReportedCostUSD, 0)
}

func addUsage(a, b Usage) (Usage, bool) {
	values := [6][2]int64{
		{a.InputTokens, b.InputTokens},
		{a.OutputTokens, b.OutputTokens},
		{a.CacheReadInputTokens, b.CacheReadInputTokens},
		{a.CacheWrite5mInputTokens, b.CacheWrite5mInputTokens},
		{a.CacheWrite1hInputTokens, b.CacheWrite1hInputTokens},
		{a.UnclassifiedCacheWriteTokens, b.UnclassifiedCacheWriteTokens},
	}
	for _, pair := range values {
		if pair[1] > math.MaxInt64-pair[0] {
			return Usage{}, false
		}
	}
	cost := a.ReportedCostUSD + b.ReportedCostUSD
	if math.IsNaN(cost) || math.IsInf(cost, 0) {
		return Usage{}, false
	}
	return Usage{
		InputTokens:                  a.InputTokens + b.InputTokens,
		OutputTokens:                 a.OutputTokens + b.OutputTokens,
		CacheReadInputTokens:         a.CacheReadInputTokens + b.CacheReadInputTokens,
		CacheWrite5mInputTokens:      a.CacheWrite5mInputTokens + b.CacheWrite5mInputTokens,
		CacheWrite1hInputTokens:      a.CacheWrite1hInputTokens + b.CacheWrite1hInputTokens,
		UnclassifiedCacheWriteTokens: a.UnclassifiedCacheWriteTokens + b.UnclassifiedCacheWriteTokens,
		ReportedCostUSD:              cost,
	}, true
}

func invalidUsage() Usage {
	return Usage{InputTokens: -1}
}
