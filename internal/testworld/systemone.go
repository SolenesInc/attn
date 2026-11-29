package testworld

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/brout/decision"
)

// SystemOneModel is the model id the fake answers with, as TypeSafe names a release of jev-latest.
const SystemOneModel = "jev-1.14.0"

// SystemOne is a fake TypeSafe: it serves POST /v1/systemone and answers choice questions as the test says.
type SystemOne struct {
	URL string

	server *httptest.Server
	stop   sync.Once
	mu     sync.Mutex
	reply  func(http.ResponseWriter, *http.Request, decision.Request)
	calls  []SystemOneCall
}

type SystemOneCall struct {
	Authorization string
	Request       decision.Request
}

// StartSystemOne starts a fake that answers each question with its first option until the test says otherwise.
func StartSystemOne(t testing.TB) *SystemOne {
	t.Helper()
	s := &SystemOne{}
	s.Choose(nil)
	mux := http.NewServeMux()
	mux.HandleFunc("POST /v1/systemone", s.serve)
	s.server = httptest.NewServer(mux)
	t.Cleanup(s.Stop)
	s.URL = s.server.URL
	return s
}

// UseTypeSafe gives the world's daemon a fake TypeSafe, so it can set the TypeSafe key, which it proves with a
// request first.
func (w *World) UseTypeSafe() *SystemOne {
	w.T.Helper()
	s := StartSystemOne(w.T)
	w.Vars = append(w.Vars, config.TypeSafeURLEnv+"="+s.URL)
	return s
}

func (s *SystemOne) serve(w http.ResponseWriter, r *http.Request) {
	body, _ := io.ReadAll(r.Body)
	req, err := decision.Parse(body)
	if err != nil {
		http.Error(w, err.Error(), http.StatusUnprocessableEntity)
		return
	}
	s.mu.Lock()
	s.calls = append(s.calls, SystemOneCall{Authorization: r.Header.Get("Authorization"), Request: req})
	reply := s.reply
	s.mu.Unlock()
	reply(w, r, req)
}

// Choose answers each question with the choice named for it, or else with its first option.
func (s *SystemOne) Choose(choices map[string]string) {
	s.answer(func(w http.ResponseWriter, _ *http.Request, req decision.Request) {
		answers := map[string]decision.Answer{}
		for name, q := range req.Questions {
			if q.Type != decision.Choice || len(q.Choices) == 0 {
				http.Error(w, fmt.Sprintf("the fake answers choice questions only; %q is %s", name, q.Type), http.StatusUnprocessableEntity)
				return
			}
			choice, ok := choices[name]
			if !ok {
				choice = q.Choices[0].Name
			}
			probabilities := map[string]float64{choice: 0.9}
			for _, o := range q.Choices {
				if o.Name != choice {
					probabilities[o.Name] = 0.1 / float64(len(q.Choices)-1)
				}
			}
			confidence := 0.9
			answers[name] = decision.Answer{Type: decision.Choice, Choice: &choice, Confidence: &confidence, Probabilities: probabilities}
		}
		_ = json.NewEncoder(w).Encode(decision.Response{Model: SystemOneModel, Answers: answers, Usage: decision.Usage{InputTokens: 1500, OutputTokens: 2}})
	})
}

// Refuse answers every request with status and TypeSafe's error shape.
func (s *SystemOne) Refuse(status int, errorType, message string) {
	s.answer(func(w http.ResponseWriter, _ *http.Request, _ decision.Request) {
		body, _ := (&decision.Error{Status: status, Type: errorType, Message: message}).MarshalJSON()
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(status)
		_, _ = w.Write(body)
	})
}

// Hang answers nothing until the caller gives up.
func (s *SystemOne) Hang() {
	s.answer(func(_ http.ResponseWriter, r *http.Request, _ decision.Request) { <-r.Context().Done() })
}

// Stop closes the fake, so a later call finds nothing listening.
func (s *SystemOne) Stop() {
	s.stop.Do(s.server.Close)
}

func (s *SystemOne) Calls() []SystemOneCall {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]SystemOneCall(nil), s.calls...)
}

func (s *SystemOne) answer(reply func(http.ResponseWriter, *http.Request, decision.Request)) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.reply = reply
}
