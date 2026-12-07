package main

import (
	"bytes"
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
	"regexp"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/testhistory"
)

var serviceRepo = regexp.MustCompile(`^[a-z0-9.-]+/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$`)

const (
	defaultHistoryURL = "https://attn-test-history.int.caketroll.cloud"
	syncRequestBudget = 2 * time.Minute
	syncConnectBudget = 10 * time.Second
)

type historyService struct {
	base   string
	token  string
	client *http.Client
}

type syncReport struct {
	uploaded, alreadyStored int
	refused, warnings       []string
}

func syncHistory(args []string) int {
	if len(args) != 0 {
		fmt.Fprint(os.Stderr, usage)
		return 2
	}
	dir, err := spoolDir()
	if err != nil {
		warn("%v", err)
		return 1
	}
	spool := testhistory.Spool{Dir: dir}
	report, err := upload(spool)
	if err == nil {
		err = pruneSpool(spool, time.Now())
	}
	pending, _ := pendingUploads(spool)
	for _, refusal := range report.refused {
		warn("refused: %s", refusal)
	}
	for _, warning := range report.warnings {
		warn("%s", warning)
	}
	if err != nil {
		warn("sync failed: %v", err)
		warn("%d receipts wait to upload", len(pending))
		return 1
	}
	fmt.Printf("test-history: uploaded %d (%d already stored); %d receipts wait to upload\n", report.uploaded, report.alreadyStored, len(pending))
	if len(report.refused) > 0 {
		return 1
	}
	return 0
}

// pruneSlack keeps this machine's receipts a day past the window, as the service does.
const pruneSlack = 24 * time.Hour

func pruneSpool(spool testhistory.Spool, now time.Time) error {
	cutoff := now.Add(-testhistory.Window - pruneSlack)
	for _, dir := range []string{spool.ReceiptsDir(), spool.UploadedDir()} {
		entries, err := os.ReadDir(dir)
		if errors.Is(err, fs.ErrNotExist) {
			continue
		}
		if err != nil {
			return err
		}
		for _, entry := range entries {
			if entry.IsDir() || strings.HasPrefix(entry.Name(), ".") {
				continue
			}
			info, err := entry.Info()
			if err == nil && info.ModTime().Before(cutoff) {
				err = os.Remove(filepath.Join(dir, entry.Name()))
			}
			if err != nil && !errors.Is(err, fs.ErrNotExist) {
				return err
			}
		}
	}
	return nil
}

func upload(spool testhistory.Spool) (syncReport, error) {
	var report syncReport
	service, err := newHistoryService()
	if err != nil {
		return report, err
	}
	pending, err := pendingUploads(spool)
	if err != nil {
		return report, err
	}
	for _, id := range pending {
		body, err := os.ReadFile(spool.ReceiptPath(id))
		if err != nil {
			return report, err
		}
		var envelope struct {
			Repo string `json:"repo"`
		}
		if err := json.Unmarshal(body, &envelope); err != nil {
			report.refused = append(report.refused, fmt.Sprintf("%s: %v", id, err))
			continue
		}
		if !serviceRepo.MatchString(envelope.Repo) {
			report.refused = append(report.refused, fmt.Sprintf("%s: repo %q is not host/owner/name; it was captured outside a checkout with an origin remote", id, envelope.Repo))
			continue
		}
		stored, refusal, warnings, err := service.put(envelope.Repo, id, body)
		if err != nil {
			return report, err
		}
		for _, warning := range warnings {
			if !slices.Contains(report.warnings, warning) {
				report.warnings = append(report.warnings, warning)
			}
		}
		if refusal != "" {
			report.refused = append(report.refused, fmt.Sprintf("%s: %s", id, refusal))
			continue
		}
		if err := markUploaded(spool, id); err != nil {
			return report, err
		}
		if stored {
			report.uploaded++
		} else {
			report.alreadyStored++
		}
	}
	return report, nil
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
	return historyService{base: base, token: strings.TrimSpace(string(token)), client: &http.Client{Timeout: syncRequestBudget, Transport: connectBudgeted()}}, nil
}

func connectBudgeted() *http.Transport {
	transport := http.DefaultTransport.(*http.Transport).Clone()
	transport.DialContext = (&net.Dialer{Timeout: syncConnectBudget}).DialContext
	transport.TLSHandshakeTimeout = syncConnectBudget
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

func pendingUploads(spool testhistory.Spool) ([]string, error) {
	paths, err := filepath.Glob(filepath.Join(spool.ReceiptsDir(), "*.json"))
	if err != nil {
		return nil, err
	}
	var pending []string
	for _, path := range paths {
		id := strings.TrimSuffix(filepath.Base(path), ".json")
		if _, err := os.Stat(filepath.Join(spool.UploadedDir(), id)); errors.Is(err, fs.ErrNotExist) {
			pending = append(pending, id)
		} else if err != nil {
			return nil, err
		}
	}
	return pending, nil
}

func markUploaded(spool testhistory.Spool, id string) error {
	if err := os.MkdirAll(spool.UploadedDir(), 0o755); err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(spool.UploadedDir(), id), nil, 0o644)
}

func (s historyService) request(method, path string, body []byte) (int, []byte, error) {
	req, err := http.NewRequest(method, s.base+path, bytes.NewReader(body))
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

func (s historyService) put(repo, id string, body []byte) (stored bool, refusal string, warnings []string, err error) {
	status, reply, err := s.request(http.MethodPut, "/v1/receipts/"+repo+"/"+url.PathEscape(id), body)
	if err != nil {
		return false, "", nil, err
	}
	switch {
	case status == http.StatusCreated || status == http.StatusOK:
		var acknowledged struct {
			Warnings []string `json:"warnings"`
		}
		_ = json.Unmarshal(reply, &acknowledged)
		return status == http.StatusCreated, "", acknowledged.Warnings, nil
	case status == http.StatusBadRequest || status == http.StatusConflict || status == http.StatusUnprocessableEntity || status == http.StatusRequestEntityTooLarge:
		return false, fmt.Sprintf("%d %s", status, strings.TrimSpace(string(reply))), nil, nil
	default:
		return false, "", nil, fmt.Errorf("PUT %s: %d %s", id, status, strings.TrimSpace(string(reply)))
	}
}

func (s historyService) get(path string, reply any) error {
	status, body, err := s.request(http.MethodGet, path, nil)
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
