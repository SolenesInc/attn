package github

import (
	"encoding/base64"
)

func GitHTTPSAuthorizationHeader(token string) string {
	if token == "" {
		return ""
	}
	return "Basic " + base64.StdEncoding.EncodeToString([]byte("x-access-token:"+token))
}
