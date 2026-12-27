package sessionmonitor

import (
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

// CostFactWindow spaces one session's session.cost.changed facts. A working agent's usage grows about every 8 s (p50 on
// the production bus, 2026-11-01); replaying that bus's 24 h to 2026-11-29 through a 30 s window cut its cost facts
// from 19,976 to 7,320 and its busiest hour from 2,493 to 949.
const CostFactWindow = 30 * time.Second

const CostFactTimer stepclock.Name = "session-cost-fact"
