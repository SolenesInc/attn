package store

import (
	"github.com/victorarias/attn/internal/protocol"
)

type GardenSeedWatch struct {
	WatcherSessionID protocol.SessionID
	SeedID           string
}
