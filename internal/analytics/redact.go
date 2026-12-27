package analytics

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
)

const hashedSubjectHexLen = 12

func HashSubject(secret []byte, subject string) string {
	if subject == "" {
		return ""
	}
	mac := hmac.New(sha256.New, secret)
	mac.Write([]byte(subject))
	return "h:" + hex.EncodeToString(mac.Sum(nil))[:hashedSubjectHexLen]
}
