package garden

import (
	"crypto/sha256"
	"encoding/json"
	"fmt"
)

const CollectionBodyVersions = "body-versions"

type seedBodyDocument struct {
	Body string          `json:"body"`
	Doc  json.RawMessage `json:"doc,omitempty"`
}

func EncodeSeedBody(body string) ([]byte, error) {
	return json.Marshal(seedBodyDocument{Body: body})
}

func BodySHA256(body string) string { return fmt.Sprintf("%x", sha256.Sum256([]byte(body))) }
