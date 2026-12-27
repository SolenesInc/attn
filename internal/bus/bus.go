package bus

import (
	"time"
)

const (
	DefaultTrimInterval = time.Hour
	DefaultPollInterval = 5 * time.Second
)

const RetentionEnv = "ATTN_BUS_RETENTION"
