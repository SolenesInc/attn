package fakeagent

import (
	"encoding/json"
	"fmt"
	"net/url"
	"time"

	"github.com/google/uuid"
)

// SignInCode is the code a fake provider's sign-in page shows: a paste_code sign-in takes it as pasted, and a browser
// sign-in takes an address whose query carries it.
const SignInCode = "4/fake-sign-in-code"

// LandedAddress is the address a browser lands on once the person signs in through a browser sign-in's link.
func LandedAddress(link string) string {
	parsed, _ := url.Parse(link)
	return "http://127.0.0.1:1455/auth/callback?code=" + url.QueryEscape(SignInCode) + "&state=" + parsed.Query().Get("state")
}

const anotherSignInsAddress = "That address is from another sign-in; open the link again and paste the address it ends on"

const (
	methodFinishInstall = "finish_install"
	methodAwaitInstall  = "await_install"
)

type stateTopic string

const (
	topicAuth    stateTopic = "auth"
	topicInstall stateTopic = "install"
)

type stateWatcher struct {
	conn  *appServerConn
	id    uint64
	topic stateTopic
}

func (s *appServer) handleAuth(c *appServerConn, id uint64, method string, raw json.RawMessage) (any, string, bool) {
	var p struct {
		Provider string `json:"provider"`
		Flow     string `json:"flow"`
		Response struct {
			Tag     string `json:"_tag"`
			Success bool   `json:"success"`
			Text    string `json:"text"`
			URL     string `json:"url"`
		} `json:"response"`
	}
	_ = json.Unmarshal(raw, &p)
	s.mu.Lock()
	defer s.mu.Unlock()
	switch method {
	case "auth/watch":
		s.watchStatesLocked(c, id, topicAuth)
		return nil, "", true
	case "install/watch":
		s.watchStatesLocked(c, id, topicInstall)
		return nil, "", true
	case "auth/start":
		provider := s.providerLocked(p.Provider)
		switch {
		case provider == nil:
			return nil, "UnknownProvider", true
		case len(provider.SignIn) == 0, provider.Status == "not_installed":
			return nil, "CannotSignIn", true
		}
		if state, running := s.states[topicAuth][p.Provider]; running && !authEnded(state["phase"]) {
			s.ownSignInLocked(state["flow"].(string), c)
			return state, "", true
		}
		flow := uuid.NewString()
		s.ownSignInLocked(flow, c)
		go s.showSignIn(p.Provider, flow, signInInteraction(*provider, flow))
		return s.stateChangedLocked(topicAuth, map[string]any{"provider": p.Provider, "flow": flow, "phase": "starting"}), "", true
	case "auth/respond", "auth/cancel":
		state, running := s.states[topicAuth][p.Provider]
		if !running || state["flow"] != p.Flow || authEnded(state["phase"]) {
			return map[string]any{"accepted": false}, "", true
		}
		interaction, _ := state["interaction"].(map[string]any)
		if method == "auth/respond" && interaction["_tag"] == "browser" && p.Response.Tag == "callback" && !fromSignIn(p.Response.URL, p.Flow) {
			return map[string]any{"accepted": false, "message": anotherSignInsAddress}, "", true
		}
		ended := map[string]any{"provider": p.Provider, "flow": p.Flow, "phase": "cancelled"}
		if method == "auth/respond" {
			ended["phase"], ended["message"] = "failed", "the sign-in did not take that answer"
			if signInAccepts(interaction["_tag"], p.Response.Tag, p.Response.Success, p.Response.Text, p.Response.URL) {
				provider := s.providerLocked(p.Provider)
				ended["phase"], ended["message"] = "succeeded", provider.Account
				s.setStatusLocked(provider, "ready")
			}
		}
		s.stateChangedLocked(topicAuth, ended)
		return map[string]any{"accepted": true}, "", true
	case "auth/logout":
		provider := s.providerLocked(p.Provider)
		if provider == nil {
			return nil, "UnknownProvider", true
		}
		s.setStatusLocked(provider, "signed_out")
		s.stateChangedLocked(topicAuth, map[string]any{"provider": p.Provider, "flow": uuid.NewString(), "phase": "signed_out"})
		return s.snapshotLocked(*provider), "", true
	case "install/start":
		provider := s.providerLocked(p.Provider)
		if provider == nil {
			return nil, "UnknownProvider", true
		}
		if state, running := s.states[topicInstall][p.Provider]; running && !installEnded(state["phase"]) {
			return state, "", true
		}
		install := uuid.NewString()
		if provider.Status != "not_installed" {
			return s.stateChangedLocked(topicInstall, map[string]any{"provider": p.Provider, "install": install, "phase": "succeeded"}), "", true
		}
		started := s.stateChangedLocked(topicInstall, map[string]any{"provider": p.Provider, "install": install, "phase": "downloading"})
		s.installsStartedLocked(p.Provider) <- struct{}{}
		return started, "", true
	case "install/remove":
		provider := s.providerLocked(p.Provider)
		switch {
		case provider == nil:
			return nil, "UnknownProvider", true
		case !provider.CanInstall:
			return nil, "CannotInstall", true
		}
		if state, running := s.states[topicInstall][p.Provider]; running && !installEnded(state["phase"]) {
			return nil, "CannotInstall", true
		}
		if provider.CanRemove {
			provider.CanRemove = false
			s.setStatusLocked(provider, "not_installed")
		}
		return s.snapshotLocked(*provider), "", true
	case "install/cancel":
		if state, running := s.states[topicInstall][p.Provider]; !running || installEnded(state["phase"]) {
			return map[string]any{"accepted": false}, "", true
		}
		state := s.states[topicInstall][p.Provider]
		s.stateChangedLocked(topicInstall, map[string]any{"provider": p.Provider, "install": state["install"], "phase": "cancelled"})
		return map[string]any{"accepted": true}, "", true
	}
	return nil, "", false
}

func (s *appServer) ownSignInLocked(flow string, c *appServerConn) {
	if s.signInOwners == nil {
		s.signInOwners = map[string]map[*appServerConn]bool{}
	}
	if s.signInOwners[flow] == nil {
		s.signInOwners[flow] = map[*appServerConn]bool{}
	}
	s.signInOwners[flow][c] = true
}

func (s *appServer) leaveSignInsLocked(c *appServerConn) {
	for provider, state := range s.states[topicAuth] {
		flow, _ := state["flow"].(string)
		owners := s.signInOwners[flow]
		if !owners[c] {
			continue
		}
		delete(owners, c)
		if len(owners) == 0 && !authEnded(state["phase"]) {
			s.stateChangedLocked(topicAuth, map[string]any{"provider": provider, "flow": flow, "phase": "cancelled"})
		}
	}
}

func (s *appServer) showSignIn(provider, flow string, interaction map[string]any) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if state := s.states[topicAuth][provider]; state["flow"] == flow && state["phase"] == "starting" {
		s.stateChangedLocked(topicAuth, map[string]any{"provider": provider, "flow": flow, "phase": "waiting", "interaction": interaction})
	}
}

func signInInteraction(p ServerProvider, flow string) map[string]any {
	switch method := p.SignIn[0]; method {
	case "paste_code", "browser":
		return map[string]any{"_tag": method, "url": "https://accounts.example/" + p.ID + "/sign-in?state=" + flow}
	default:
		return map[string]any{"_tag": "terminal", "command": []string{p.ID, "auth", "login"}, "env": map[string]string{}}
	}
}

func signInAccepts(waitsOn any, answer string, exitedZero bool, text, url string) bool {
	switch waitsOn {
	case "terminal":
		return answer == "terminal_exited" && exitedZero
	case "paste_code":
		return answer == "code" && text == SignInCode
	case "browser":
		return answer == "callback" && landedCode(url) == SignInCode
	}
	return false
}

func fromSignIn(address, flow string) bool {
	parsed, err := url.Parse(address)
	return err == nil && parsed.Query().Get("state") == flow
}

func landedCode(address string) string {
	parsed, _ := url.Parse(address)
	return parsed.Query().Get("code")
}

func authEnded(phase any) bool {
	return phase != "starting" && phase != "waiting" && phase != "verifying"
}

func installEnded(phase any) bool {
	return phase != "downloading" && phase != "verifying"
}

func (s *appServer) setStatusLocked(provider *ServerProvider, status string) {
	provider.Status = status
	if s.healthRead != nil {
		s.healthRead[provider.ID] = status
	}
}

func (s *appServer) watchStatesLocked(c *appServerConn, id uint64, topic stateTopic) {
	s.stateWatchers = append(s.stateWatchers, stateWatcher{conn: c, id: id, topic: topic})
	states := []any{}
	for _, state := range s.states[topic] {
		states = append(states, state)
	}
	if len(states) > 0 {
		c.send(map[string]any{"jsonrpc": "2.0", "chunk": true, "id": id, "result": states})
	}
}

func (s *appServer) stateChangedLocked(topic stateTopic, state map[string]any) map[string]any {
	if s.states == nil {
		s.states = map[stateTopic]map[string]map[string]any{}
	}
	if s.states[topic] == nil {
		s.states[topic] = map[string]map[string]any{}
	}
	s.states[topic][state["provider"].(string)] = state
	for _, w := range s.stateWatchers {
		if w.topic == topic {
			w.conn.send(map[string]any{"jsonrpc": "2.0", "chunk": true, "id": w.id, "result": []any{state}})
		}
	}
	return state
}

func (s *appServer) unwatchStatesLocked(c *appServerConn, id *uint64) {
	kept := s.stateWatchers[:0]
	for _, w := range s.stateWatchers {
		if w.conn != c || (id != nil && w.id != *id) {
			kept = append(kept, w)
		}
	}
	s.stateWatchers = kept
}

func (s *appServer) installsStartedLocked(provider string) chan struct{} {
	if s.installsStarted == nil {
		s.installsStarted = map[string]chan struct{}{}
	}
	if s.installsStarted[provider] == nil {
		s.installsStarted[provider] = make(chan struct{}, 16)
	}
	return s.installsStarted[provider]
}

func (s *appServer) handleAuthKit(method string, raw json.RawMessage) (any, error, bool) {
	if method != methodFinishInstall && method != methodAwaitInstall {
		return nil, nil, false
	}
	var p serverThreadParams
	if err := json.Unmarshal(raw, &p); err != nil {
		return nil, err, true
	}
	if method == methodAwaitInstall {
		s.mu.Lock()
		started := s.installsStartedLocked(p.Text)
		s.mu.Unlock()
		select {
		case <-started:
			return struct{}{}, nil, true
		case <-time.After(HangGuard):
			return nil, fmt.Errorf("no install of %s started within %s", p.Text, HangGuard), true
		}
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if state, running := s.states[topicInstall][p.Text]; !running || installEnded(state["phase"]) {
		return nil, fmt.Errorf("no install of %s is running", p.Text), true
	}
	ended := map[string]any{"provider": p.Text, "install": s.states[topicInstall][p.Text]["install"], "phase": p.Outcome}
	if p.Outcome == "succeeded" {
		provider := s.providerLocked(p.Text)
		provider.CanRemove = true
		s.setStatusLocked(provider, "signed_out")
	} else {
		ended["message"] = "the download did not match its checksum"
	}
	s.stateChangedLocked(topicInstall, ended)
	return struct{}{}, nil, true
}

// AwaitInstall waits until an install of the provider starts downloading.
func (s *AppServer) AwaitInstall(provider string) {
	s.t.Helper()
	s.call(methodAwaitInstall, serverThreadParams{Text: provider}, nil)
}

// FinishInstall ends the provider's running install with outcome, succeeded or failed; a succeeded install leaves the
// provider signed out, with its program one install/remove can take away.
func (s *AppServer) FinishInstall(provider, outcome string) {
	s.t.Helper()
	s.call(methodFinishInstall, serverThreadParams{Text: provider, Outcome: outcome}, nil)
}

func (s *appServer) snapshotLocked(p ServerProvider) map[string]any {
	health := map[string]any{"status": s.healthRead[p.ID], "checkedAt": 0}
	if s.healthRead == nil {
		health["status"] = p.Status
	}
	if health["status"] == "ready" && p.Account != "" {
		health["account"] = p.Account
	}
	if p.CanInstall && health["status"] == "not_installed" {
		health["canInstall"] = true
	}
	if p.CanRemove && health["status"] != "not_installed" {
		health["canRemove"] = true
	}
	signIn := append([]string{}, p.SignIn...)
	name := p.Name
	if name == "" {
		name = p.ID
	}
	snapshot := map[string]any{"id": p.ID, "name": name, "driver": p.ID, "signIn": signIn, "health": health}
	if p.Ephemeral != nil {
		snapshot["ephemeral"] = *p.Ephemeral
	}
	return snapshot
}
