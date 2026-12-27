package sessionmonitor

import (
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

// 11% of 4,234 Claude turns on oma ran past 20 minutes, 2026-11-14 to 2026-12-06 (turn_duration in ~/.claude/projects).
const OvertimeAfter = 20 * time.Minute

const OvertimeTimer stepclock.Name = "run-overtime"

const OvertimeRanLong = "ran_long"
