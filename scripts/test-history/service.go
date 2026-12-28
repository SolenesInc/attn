package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/testhistory"
)

const (
	defaultHistoryURL = "https://attn-test-history.int.caketroll.cloud"
	requestBudget     = 2 * time.Minute
	connectBudget     = 10 * time.Second
)

type historyService struct {
	base   string
	token  string
	client *http.Client
}

func newHistoryService() (historyService, error) {
	base := strings.TrimSuffix(os.Getenv("ATTN_TEST_HISTORY_URL"), "/")
	if base == "" {
		base = defaultHistoryURL
	}
	path, err := tokenPath()
	if err != nil {
		return historyService{}, err
	}
	token, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		return historyService{}, fmt.Errorf("no service token at %s; docs/internal/test-history.md says how to provision it", path)
	}
	if err != nil {
		return historyService{}, err
	}
	return historyService{base: base, token: strings.TrimSpace(string(token)), client: &http.Client{Timeout: requestBudget, Transport: connectBudgeted()}}, nil
}

func connectBudgeted() *http.Transport {
	transport := http.DefaultTransport.(*http.Transport).Clone()
	transport.DialContext = (&net.Dialer{Timeout: connectBudget}).DialContext
	transport.TLSHandshakeTimeout = connectBudget
	return transport
}

func tokenPath() (string, error) {
	config := os.Getenv("XDG_CONFIG_HOME")
	if config == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			return "", err
		}
		config = filepath.Join(home, ".config")
	}
	return filepath.Join(config, "attn-test-history", "token"), nil
}

func (s historyService) request(path string) (int, []byte, error) {
	req, err := http.NewRequest(http.MethodGet, s.base+path, nil)
	if err != nil {
		return 0, nil, err
	}
	req.Header.Set("Authorization", "Bearer "+s.token)
	resp, err := s.client.Do(req)
	if err != nil {
		return 0, nil, err
	}
	defer resp.Body.Close()
	reply, err := io.ReadAll(resp.Body)
	return resp.StatusCode, reply, err
}

func (s historyService) get(path string, reply any) error {
	status, body, err := s.request(path)
	if err != nil {
		return err
	}
	if status != http.StatusOK {
		return fmt.Errorf("GET %s: %d %s", path, status, strings.TrimSpace(string(body)))
	}
	return json.Unmarshal(body, reply)
}

func (s historyService) failures(repo string) (testhistory.MainFailures, error) {
	var reply testhistory.MainFailures
	return reply, s.get("/v1/failures?repo="+url.QueryEscape(repo), &reply)
}

func (s historyService) unit(repo, unit string) (testhistory.UnitHistory, error) {
	var reply testhistory.UnitHistory
	return reply, s.get("/v1/unit?repo="+url.QueryEscape(repo)+"&unit="+url.QueryEscape(unit), &reply)
}
