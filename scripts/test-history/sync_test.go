package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"io"
	"io/fs"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/testhistory"
)

const (
	serviceToken       = "sync-test-token"
	checkoutRepository = "acme/attn"
)

type storedReceipt struct {
	repo, id string
	body     []byte
}

type fakeHistoryService struct {
	mu       sync.Mutex
	receipts []storedReceipt
	main     []string
	head     time.Time
	puts     int
	down     bool
	refuse   map[string]bool
	warnings []string
	server   *httptest.Server
}

func newFakeHistoryService(t *testing.T) *fakeHistoryService {
	s := &fakeHistoryService{refuse: map[string]bool{}}
	s.server = httptest.NewServer(http.HandlerFunc(s.serve))
	t.Cleanup(s.server.Close)
	return s
}

func (s *fakeHistoryService) add(repo, id string, body []byte) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.receipts = append(s.receipts, storedReceipt{strings.ToLower(repo), id, bytes.TrimSpace(body)})
}

// follow is the collector following main: oldest commit first, and the head's commit time.
func (s *fakeHistoryService) follow(main []string, head time.Time) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.main, s.head = main, head
}

func (s *fakeHistoryService) serve(w http.ResponseWriter, r *http.Request) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.down {
		http.Error(w, "unavailable", http.StatusServiceUnavailable)
		return
	}
	if r.Header.Get("Authorization") != "Bearer "+serviceToken {
		http.Error(w, "unauthorized", http.StatusUnauthorized)
		return
	}
	switch {
	case r.Method == http.MethodPut && strings.HasPrefix(r.URL.Path, "/v1/receipts/"):
		s.puts++
		rest := strings.TrimPrefix(r.URL.Path, "/v1/receipts/")
		repo, id := strings.ToLower(rest[:strings.LastIndex(rest, "/")]), rest[strings.LastIndex(rest, "/")+1:]
		body, _ := io.ReadAll(r.Body)
		body = bytes.TrimSpace(body)
		if s.refuse[id] {
			http.Error(w, `{"error":"conflict"}`, http.StatusConflict)
			return
		}
		status, word := http.StatusCreated, "stored"
		for _, existing := range s.receipts {
			if existing.repo == repo && existing.id == id {
				if !bytes.Equal(existing.body, body) {
					w.WriteHeader(http.StatusConflict)
					return
				}
				status, word = http.StatusOK, "already-stored"
			}
		}
		if status == http.StatusCreated {
			s.receipts = append(s.receipts, storedReceipt{repo, id, body})
		}
		w.WriteHeader(status)
		json.NewEncoder(w).Encode(map[string]any{"status": word, "warnings": s.warnings})
	case r.Method == http.MethodGet && r.URL.Path == "/v1/failures":
		state, health, _, ok := s.summary(r.URL.Query().Get("repo"))
		if !ok {
			http.Error(w, "main not followed yet", http.StatusServiceUnavailable)
			return
		}
		lanes := health.Failures().Lanes()
		for i := range lanes {
			lanes[i].PassRevisions = nil
		}
		json.NewEncoder(w).Encode(testhistory.MainFailures{HistoryState: state, Lanes: lanes})
	case r.Method == http.MethodGet && r.URL.Path == "/v1/unit":
		unit := r.URL.Query().Get("unit")
		state, health, costs, ok := s.summary(r.URL.Query().Get("repo"))
		if !ok {
			http.Error(w, "main not followed yet", http.StatusServiceUnavailable)
			return
		}
		lanes := health.Failures()[unit]
		sort.Slice(lanes, func(i, j int) bool { return lanes[i].Lane < lanes[j].Lane })
		json.NewEncoder(w).Encode(testhistory.UnitHistory{HistoryState: state, Unit: unit, Lanes: lanes, Costs: costs.Unit(unit)})
	default:
		http.NotFound(w, r)
	}
}

// summary answers as the service does, with attn's own rules over the
// receipts that started inside the window before main's head.
func (s *fakeHistoryService) summary(repo string) (testhistory.HistoryState, testhistory.Health, testhistory.CostBook, bool) {
	if len(s.main) == 0 {
		return testhistory.HistoryState{}, testhistory.Health{}, nil, false
	}
	main := testhistory.NewMainline(s.main)
	since := s.head.Add(-testhistory.Window)
	var receipts []testhistory.Receipt
	costs := testhistory.CostBook{}
	for _, stored := range s.receipts {
		var receipt testhistory.Receipt
		if stored.repo != strings.ToLower(repo) || json.Unmarshal(stored.body, &receipt) != nil || receipt.Command.StartedAt.Before(since) {
			continue
		}
		receipts = append(receipts, receipt)
		costs.Add(receipt)
	}
	state := testhistory.HistoryState{MainHead: s.main[len(s.main)-1], MainCommits: len(s.main), Receipts: len(receipts), WindowStart: since, BehindHead: len(s.main)}
	for _, receipt := range receipts {
		if position, ok := testhistory.HealthEvidence(receipt, main); ok && len(s.main)-1-position < state.BehindHead {
			state.NewestEvidence, state.BehindHead = receipt.Revision.Commit, len(s.main)-1-position
		}
	}
	return state, testhistory.BuildHealth(receipts, main), costs, true
}

func (s *fakeHistoryService) putCount() int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.puts
}

func (s *fakeHistoryService) stored(id string) []byte {
	s.mu.Lock()
	defer s.mu.Unlock()
	for _, r := range s.receipts {
		if r.id == id {
			return r.body
		}
	}
	return nil
}

type syncWorld struct {
	t       *testing.T
	spool   string
	config  string
	service *fakeHistoryService
}

func newSyncWorld(t *testing.T) *syncWorld {
	w := &syncWorld{t: t, spool: t.TempDir(), config: t.TempDir(), service: newFakeHistoryService(t)}
	if err := os.MkdirAll(filepath.Join(w.config, "attn-test-history"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(w.config, "attn-test-history", "token"), []byte(serviceToken+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	return w
}

func (w *syncWorld) captureReceipt() string {
	w.t.Helper()
	before := map[string]bool{}
	for _, r := range sealedReceipts(w.t, w.spool) {
		before[r.InvocationID] = true
	}
	cmd := historyCommand(w.t, w.spool, fixtureModule(w.t), "capture", "go", "--", "-count=1", "-run", "TestPasses", "./good")
	cmd.Env = append(cmd.Env, "GITHUB_REPOSITORY="+checkoutRepository)
	if out, err := cmd.CombinedOutput(); err != nil {
		w.t.Fatalf("capture: %v\n%s", err, out)
	}
	for _, r := range sealedReceipts(w.t, w.spool) {
		if !before[r.InvocationID] {
			return r.InvocationID
		}
	}
	w.t.Fatal("capture sealed no receipt")
	return ""
}

func (w *syncWorld) syncCommand() *exec.Cmd {
	w.t.Helper()
	cmd := historyCommand(w.t, w.spool, fixtureModule(w.t), "sync")
	cmd.Env = append(cmd.Env, "ATTN_TEST_HISTORY_URL="+w.service.server.URL, "XDG_CONFIG_HOME="+w.config, "GITHUB_REPOSITORY="+checkoutRepository)
	return cmd
}

func (w *syncWorld) sync() (stdout, stderr string, code int) {
	w.t.Helper()
	cmd := w.syncCommand()
	var out, errOut bytes.Buffer
	cmd.Stdout, cmd.Stderr = &out, &errOut
	code = exitCode(cmd.Run())
	return out.String(), errOut.String(), code
}

func TestSyncUploadsEachReceiptOnce(t *testing.T) {
	t.Parallel()
	w := newSyncWorld(t)
	mine := w.captureReceipt()

	out, errOut, code := w.sync()
	if code != 0 || !strings.Contains(out, "uploaded 1 (0 already stored); 0 receipts wait to upload") {
		t.Fatalf("first sync exited %d\nstdout: %s\nstderr: %s", code, out, errOut)
	}
	sealed, _ := os.ReadFile(filepath.Join(w.spool, "receipts", mine+".json"))
	if !bytes.Equal(w.service.stored(mine), bytes.TrimSpace(sealed)) {
		t.Fatal("the service did not receive the sealed receipt's bytes")
	}

	puts := w.service.putCount()
	out, errOut, code = w.sync()
	if code != 0 || !strings.Contains(out, "uploaded 0 (0 already stored)") || w.service.putCount() != puts {
		t.Fatalf("second sync exited %d, %d new uploads\nstdout: %s\nstderr: %s", code, w.service.putCount()-puts, out, errOut)
	}
}

func TestReceiptsThatCannotUploadAreReportedAndOfferedAgain(t *testing.T) {
	t.Parallel()
	w := newSyncWorld(t)
	module := t.TempDir()
	for name, content := range map[string]string{
		"go.mod":          "module outside\n\ngo 1.22\n",
		"outside_test.go": "package outside\n\nimport \"testing\"\n\nfunc TestPasses(t *testing.T) {}\n",
	} {
		if err := os.WriteFile(filepath.Join(module, name), []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	cmd := historyCommand(t, w.spool, module, "capture", "go", "--", "-count=1", ".")
	cmd.Env = append(cmd.Env, "GITHUB_REPOSITORY=", "GIT_CEILING_DIRECTORIES="+filepath.Dir(module))
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("capture outside a checkout: %v\n%s", err, out)
	}
	orphan := sealedReceipts(t, w.spool)[0]
	if orphan.Repo != "unknown" {
		t.Fatalf("receipt captured outside a checkout has repo %q", orphan.Repo)
	}
	orphanRefused := "refused: " + orphan.InvocationID + `: repo "unknown"`
	id := w.captureReceipt()
	other := w.captureReceipt()
	w.service.mu.Lock()
	w.service.refuse[id] = true
	w.service.mu.Unlock()

	out, errOut, code := w.sync()
	if code != 1 || !strings.Contains(errOut, orphanRefused) || !strings.Contains(errOut, "refused: "+id+": 409") {
		t.Fatalf("refused sync exited %d\nstdout: %s\nstderr: %s", code, out, errOut)
	}
	if w.service.stored(other) == nil {
		t.Fatalf("the refused receipts stopped the rest of the upload\nstdout: %s\nstderr: %s", out, errOut)
	}

	w.setDown(true)
	_, errOut, code = w.sync()
	if code != 1 || !strings.Contains(errOut, "sync failed") || !strings.Contains(errOut, "2 receipts wait to upload") {
		t.Fatalf("sync against an unavailable service exited %d\nstderr: %s", code, errOut)
	}

	w.setDown(false)
	w.service.mu.Lock()
	w.service.refuse[id] = false
	w.service.mu.Unlock()
	out, errOut, code = w.sync()
	if code != 1 || !strings.Contains(out, "uploaded 1 ") || w.service.stored(id) == nil || !strings.Contains(errOut, orphanRefused) {
		t.Fatalf("sync after the service recovered and the refusal cleared exited %d\nstdout: %s\nstderr: %s", code, out, errOut)
	}
}

func TestSyncPrintsEachServiceWarningOnce(t *testing.T) {
	t.Parallel()
	w := newSyncWorld(t)
	w.captureReceipt()
	w.captureReceipt()
	warning := "attn-test-history stored 300 bytes of receipts in the last 24 h, past its tripwire of 200 bytes"
	w.service.mu.Lock()
	w.service.warnings = []string{warning}
	w.service.mu.Unlock()

	out, errOut, code := w.sync()
	if code != 0 || !strings.Contains(out, "uploaded 2 ") || strings.Count(errOut, warning) != 1 {
		t.Fatalf("sync exited %d\nstdout: %s\nstderr: %s", code, out, errOut)
	}
}

func (w *syncWorld) setDown(down bool) {
	w.service.mu.Lock()
	w.service.down = down
	w.service.mu.Unlock()
}

func TestSyncForgetsReceiptsOlderThanTheWindow(t *testing.T) {
	t.Parallel()
	w := newSyncWorld(t)
	old := w.captureReceipt()
	recent := w.captureReceipt()
	if out, errOut, code := w.sync(); code != 0 {
		t.Fatalf("first sync exited %d\nstdout: %s\nstderr: %s", code, out, errOut)
	}
	spool := testhistory.Spool{Dir: w.spool}
	aged := time.Now().Add(-testhistory.Window - 2*24*time.Hour)
	for _, path := range []string{spool.ReceiptPath(old), filepath.Join(spool.UploadedDir(), old)} {
		if err := os.Chtimes(path, aged, aged); err != nil {
			t.Fatal(err)
		}
	}
	if out, errOut, code := w.sync(); code != 0 {
		t.Fatalf("second sync exited %d\nstdout: %s\nstderr: %s", code, out, errOut)
	}
	for _, path := range []string{spool.ReceiptPath(old), filepath.Join(spool.UploadedDir(), old)} {
		if _, err := os.Stat(path); !errors.Is(err, fs.ErrNotExist) {
			t.Errorf("kept %s, older than the window: %v", path, err)
		}
	}
	if _, err := os.Stat(spool.ReceiptPath(recent)); err != nil {
		t.Errorf("forgot this machine's receipt inside the window: %v", err)
	}
}
