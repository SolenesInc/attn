package server

import (
	"crypto/sha256"
	"encoding/hex"

	"github.com/victorarias/attn/internal/harness"
)

func ProfileKey(profile string) string {
	sum := sha256.Sum256([]byte(profile))
	return hex.EncodeToString(sum[:4])
}

func TerminalID(prefix, profile string) harness.TerminalID {
	return harness.TerminalID(prefix + ProfileKey(profile))
}
