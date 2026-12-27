package cloudlink

import (
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

const (
	PingTimer          stepclock.Name = "cloud-ping"
	PairingExpiryTimer stepclock.Name = "pairing-code-expiry"
)

const PairingLifetime = 10 * time.Minute
