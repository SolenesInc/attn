package sdkparity

import (
	"encoding/json"
	"net/http"
	"slices"
	"strings"
)

var secretHeaders = []string{"authorization", "x-api-key"}

func SummarizeRequest(body []byte, header http.Header) json.RawMessage {
	headers := map[string]any{}
	for name, values := range header {
		lower := strings.ToLower(name)
		switch {
		case slices.Contains(secretHeaders, lower):
			headers[lower] = SecretPlaceholder
		case lower == "anthropic-beta":
			betas := []string{}
			for _, v := range values {
				for _, beta := range strings.Split(v, ",") {
					betas = append(betas, strings.TrimSpace(beta))
				}
			}
			headers[lower] = betas
		case len(values) == 1:
			headers[lower] = values[0]
		default:
			headers[lower] = values
		}
	}
	summary := map[string]any{"headers": headers}
	if v, err := decodeJSON(body); err == nil && len(body) > 0 {
		summary["body"] = v
	} else if len(body) > 0 {
		summary["body"] = string(body)
	}
	return encodeJSON(summary)
}
