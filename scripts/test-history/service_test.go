package main

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"sort"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/testhistory"
)

const (
	serviceToken       = "test-token"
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
	down     bool
	server   *httptest.Server
}

func newFakeHistoryService(t *testing.T) *fakeHistoryService {
	s := &fakeHistoryService{}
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
