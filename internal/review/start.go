package review

import (
	"crypto/sha256"
	"encoding/hex"
)

func refPrefix(document string) string {
	sum := sha256.Sum256([]byte(document))
	return "refs/attn/review/" + hex.EncodeToString(sum[:8])
}

func SentRef(document string) string { return refPrefix(document) + "/sent" }
