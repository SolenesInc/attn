package github

import (
	"net/http"
	"os"
)

const MockGatewayEnv = "ATTN_MOCK_GH_GATEWAY"

type mockGateway struct{ address string }

func mockGatewayTransport() http.RoundTripper {
	if address := os.Getenv(MockGatewayEnv); address != "" {
		return mockGateway{address}
	}
	return nil
}

func (g mockGateway) RoundTrip(req *http.Request) (*http.Response, error) {
	sent := req.Clone(req.Context())
	sent.Host = req.URL.Host
	sent.Header.Set("X-Forwarded-Proto", req.URL.Scheme)
	sent.URL.Scheme, sent.URL.Host = "http", g.address
	return http.DefaultTransport.RoundTrip(sent)
}
