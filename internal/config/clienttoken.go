package config

import (
	"os"
	"path/filepath"
	"strings"
)

const ClientTokenFile = "client-token"

func ClientTokenPath() string {
	return filepath.Join(attnDir(), ClientTokenFile)
}

func ClientToken() string {
	if token := strings.TrimSpace(os.Getenv("ATTN_CLIENT_TOKEN")); token != "" {
		return token
	}
	data, err := os.ReadFile(ClientTokenPath())
	if err != nil {
		return ""
	}
	return strings.TrimSpace(string(data))
}
