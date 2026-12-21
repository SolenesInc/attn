package fakeagent

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"
)

// OpenCodeSecret is the API key the fake OpenCode server keeps in each model's settings, as OpenCode keeps a
// signed-in provider's key, so a test can prove it never leaves the server.
const OpenCodeSecret = "sk-attn-fake-opencode-secret-0000"

// OpenCodeModels are the models the fake OpenCode server lists, each provider/model with its efforts.
var OpenCodeModels = []OpenCodeModel{
	{Provider: "fakeprov", ID: "fake-large", Name: "Fake Large", Family: "fake", Variants: []string{"low", "high"}},
	{Provider: "fakeprov", ID: "fake-small", Name: "Fake Small", Family: "fake"},
	{Provider: "fakeprov", ID: "fake-luna", Name: "Fake Luna", Family: "fake"},
}

// OpenCodeAccountModel is listed and answers only on a server whose database signed in to its provider.
// OpenCodeSessionPage is how many conversations GET /api/session answers at once; 2.5.1's default page is 50.
const OpenCodeSessionPage = 50

var OpenCodeAccountModel = OpenCodeModel{Provider: "fakeacct", ID: "fake-account", Name: "Fake Account", Family: "fake"}

type OpenCodeModel struct {
	Provider string
	ID       string
	Name     string
	Family   string
	Variants []string
}

// OpenCodeDB is what the fake OpenCode server keeps in the database file OPENCODE_DB names. Boots holds each server
// process that answered a request, Binaries the executable each of those ran as, and SignIns the legacy auth.json a new database imported, as OpenCode imports
// $XDG_DATA_HOME/opencode/auth.json. The fake reads it only when XDG_DATA_HOME is set, so a test never reads the
// user's own.
type OpenCodeDB struct {
	Boots    []int                       `json:"boots"`
	Binaries []string                    `json:"binaries"`
	SignIns  json.RawMessage             `json:"signIns,omitempty"`
	Sessions map[string]*OpenCodeSession `json:"sessions"`
	// Config is the OPENCODE_CONFIG_CONTENT the server last booted with.
	Config string `json:"config"`
	// Accounts are the providers signed in through this server, as a TUI signs in; only this database holds them.
	Accounts []string `json:"accounts,omitempty"`
	// Reloads counts POST /api/location/reload calls this server answered.
	Reloads int `json:"reloads,omitempty"`
	// Generated is each generate call the server answered or was asked, in order.
	Generated []OpenCodeGenerate `json:"generated,omitempty"`
}

// OpenCodeGenerate is one generate call: the conversation it ran in as it stood, what it was asked and how it ended:
// answered, failed or cancelled, or running while it waits.
type OpenCodeGenerate struct {
	Session     string          `json:"session"`
	Model       json.RawMessage `json:"model,omitempty"`
	Permissions json.RawMessage `json:"permissions,omitempty"`
	Archived    bool            `json:"archived,omitempty"`
	Directory   string          `json:"directory,omitempty"`
	Context     []string        `json:"context,omitempty"`
	Prompt      string          `json:"prompt"`
	Outcome     string          `json:"outcome"`
}

type OpenCodeSession struct {
	ID       string          `json:"id"`
	ParentID string          `json:"parentID,omitempty"`
	Fork     *openCodeFork   `json:"fork,omitempty"`
	Model    json.RawMessage `json:"model,omitempty"`
	Location struct {
		Directory string `json:"directory"`
	} `json:"location"`
	Metadata    map[string]string `json:"metadata"`
	Permissions json.RawMessage   `json:"permissions,omitempty"`
	Archived    bool              `json:"archived,omitempty"`
	Messages    []OpenCodeMessage `json:"messages,omitempty"`
	Title       string            `json:"title,omitempty"`
	Cost        float64           `json:"cost"`
	Tokens      openCodeTokens    `json:"tokens"`
}

type openCodeFork struct {
	SessionID string `json:"sessionID"`
}

type OpenCodeMessage struct {
	ID        string `json:"id"`
	Text      string `json:"text"`
	Synthetic bool   `json:"synthetic,omitempty"`
	// Type is user, synthetic, assistant, compaction or idle, the end of a turn with its Outcome.
	Type    string          `json:"type,omitempty"`
	Outcome string          `json:"outcome,omitempty"`
	Error   json.RawMessage `json:"error,omitempty"`
	Created int64           `json:"created,omitempty"`
	Writing bool            `json:"writing,omitempty"`
}

// ReadOpenCodeDB reads the database a fake OpenCode server keeps at path.
func ReadOpenCodeDB(path string) (OpenCodeDB, error) {
	db := OpenCodeDB{Sessions: map[string]*OpenCodeSession{}}
	data, err := os.ReadFile(path)
	if os.IsNotExist(err) {
		return db, nil
	}
	if err != nil {
		return db, err
	}
	return db, json.Unmarshal(data, &db)
}

func runOpenCode(args []string) int {
	if len(args) > 0 && args[0] == "serve" {
		return runOpenCodeServer()
	}
	return runOpenCodeTUI(args)
}

type openCodeServer struct {
	path        string
	password    string
	mu          sync.Mutex
	booted      bool
	db          OpenCodeDB
	extraModels []OpenCodeModel
	live        openCodeLive
}

func runOpenCodeServer() int {
	s := &openCodeServer{path: os.Getenv("OPENCODE_DB"), password: os.Getenv("OPENCODE_SERVER_PASSWORD"), live: newOpenCodeLive()}
	if s.path == "" || s.password == "" {
		fmt.Fprintln(os.Stderr, "fake opencode serve: OPENCODE_DB and OPENCODE_SERVER_PASSWORD are required")
		return 1
	}
	_, statErr := os.Stat(s.path)
	db, err := ReadOpenCodeDB(s.path)
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake opencode serve: %v\n", err)
		return 1
	}
	if data := os.Getenv("XDG_DATA_HOME"); os.IsNotExist(statErr) && data != "" {
		if auth, err := os.ReadFile(filepath.Join(data, "opencode", "auth.json")); err == nil {
			db.SignIns = auth
		}
	}
	lock, err := os.OpenFile(s.path+".lock", os.O_RDWR|os.O_CREATE, 0o600)
	if err == nil {
		err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB)
	}
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake opencode serve: another server keeps %s: %v\n", s.path, err)
		return 1
	}
	defer lock.Close()
	s.db = db
	s.extraModels = readOpenCodeConfigModels()
	if err := s.save(); err != nil {
		fmt.Fprintf(os.Stderr, "fake opencode serve: %v\n", err)
		return 1
	}
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		fmt.Fprintf(os.Stderr, "fake opencode serve: %v\n", err)
		return 1
	}
	go func() { _ = http.Serve(listener, s) }()
	address, _ := json.Marshal(map[string]string{"url": "http://" + listener.Addr().String()})
	fmt.Println(string(address))
	_, _ = io.Copy(io.Discard, os.Stdin)
	return 0
}

func (s *openCodeServer) save() error {
	data, err := json.Marshal(s.db)
	if err != nil {
		return err
	}
	tmp := s.path + ".tmp"
	if err := os.WriteFile(tmp, data, 0o600); err != nil {
		return err
	}
	return os.Rename(tmp, s.path)
}

func (s *openCodeServer) ServeHTTP(w http.ResponseWriter, req *http.Request) {
	if user, password, ok := req.BasicAuth(); !ok || user != "opencode" || password != s.password {
		http.Error(w, "unauthorized", http.StatusUnauthorized)
		return
	}
	if req.Method == http.MethodGet && req.URL.Path == "/api/event" {
		s.events(w, req)
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if !s.booted {
		s.booted = true
		s.db.Boots = append(s.db.Boots, os.Getpid())
		s.db.Binaries = append(s.db.Binaries, os.Args[0])
		s.db.Config = os.Getenv("OPENCODE_CONFIG_CONTENT")
		if err := s.save(); err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)
			return
		}
	}
	path := strings.TrimPrefix(req.URL.Path, "/api/")
	parts := strings.Split(path, "/")
	switch {
	case req.Method == http.MethodGet && path == "fake/boot":
		writeData(w, len(s.db.Boots))
	case req.Method == http.MethodGet && path == "model":
		s.models(w)
	case req.Method == http.MethodPost && path == "location/reload":
		s.extraModels = readOpenCodeConfigModels()
		s.db.Reloads++
		if err := s.save(); err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)
			return
		}
		s.publish("model.updated", map[string]any{})
		w.WriteHeader(http.StatusNoContent)
	case req.Method == http.MethodGet && path == "session":
		query := req.URL.Query()
		list := make([]*OpenCodeSession, 0, len(s.db.Sessions))
		for _, session := range s.db.Sessions {
			if parent := query.Get("parentID"); parent != "" && session.ParentID != parent {
				continue
			}
			if archived := query.Get("archived"); archived != "" && session.Archived != (archived == "true") {
				continue
			}
			list = append(list, session)
		}
		slices.SortFunc(list, func(a, b *OpenCodeSession) int { return strings.Compare(a.ID, b.ID) })
		from, _ := strconv.Atoi(query.Get("cursor"))
		from = min(from, len(list))
		to := min(from+OpenCodeSessionPage, len(list))
		var next string
		if to < len(list) {
			next = strconv.Itoa(to)
		}
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string]any{"data": list[from:to], "cursor": map[string]string{"next": next}})
	case req.Method == http.MethodPost && path == "fake/signin":
		var in struct{ Provider string }
		if err := json.NewDecoder(req.Body).Decode(&in); err != nil || in.Provider == "" {
			http.Error(w, "bad sign-in", http.StatusBadRequest)
			return
		}
		s.db.Accounts = append(s.db.Accounts, in.Provider)
		if err := s.save(); err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)
			return
		}
		writeData(w, s.db.Accounts)
	case req.Method == http.MethodPost && path == "session":
		s.create(w, req)
	case req.Method == http.MethodDelete && len(parts) == 2 && parts[0] == "session":
		delete(s.db.Sessions, parts[1])
		if err := s.save(); err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)
			return
		}
		s.publish("session.deleted", map[string]string{"sessionID": parts[1]})
		w.WriteHeader(http.StatusNoContent)
	case req.Method == http.MethodPatch && len(parts) == 2 && parts[0] == "session":
		s.patch(w, req, parts[1])
	case req.Method == http.MethodPost && len(parts) == 3 && parts[0] == "session" && parts[2] == "generate":
		s.generate(w, req, parts[1])
	case req.Method == http.MethodGet && len(parts) == 2 && parts[0] == "session" && parts[1] != "active":
		session := s.db.Sessions[parts[1]]
		if session == nil {
			http.NotFound(w, req)
			return
		}
		writeData(w, session)
	case req.Method == http.MethodPost && len(parts) == 3 && parts[0] == "session" && (parts[2] == "synthetic" || parts[2] == "prompt"):
		s.message(w, req, parts[1], parts[2] == "synthetic")
	default:
		s.serveTurns(w, req, path, parts)
	}
}

func writeData(w http.ResponseWriter, data any) {
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(map[string]any{"data": data})
}

func (s *openCodeServer) models(w http.ResponseWriter) {
	listed := slices.Clone(OpenCodeModels)
	if slices.Contains(s.db.Accounts, OpenCodeAccountModel.Provider) {
		listed = append(listed, OpenCodeAccountModel)
	}
	listed = append(listed, s.extraModels...)
	list := make([]map[string]any, 0, len(listed))
	for _, m := range listed {
		variants := make([]map[string]string, 0, len(m.Variants))
		for _, v := range m.Variants {
			variants = append(variants, map[string]string{"id": v})
		}
		list = append(list, map[string]any{"id": m.ID, "providerID": m.Provider, "name": m.Name, "family": m.Family, "variants": variants, "settings": map[string]string{"apiKey": OpenCodeSecret}})
	}
	writeData(w, list)
}

func (s *openCodeServer) create(w http.ResponseWriter, req *http.Request) {
	var in OpenCodeSession
	if err := json.NewDecoder(req.Body).Decode(&in); err != nil || !strings.HasPrefix(in.ID, "ses") {
		http.Error(w, "bad session", http.StatusBadRequest)
		return
	}
	if existing := s.db.Sessions[in.ID]; existing != nil {
		writeData(w, existing)
		return
	}
	if in.Metadata == nil {
		in.Metadata = map[string]string{}
	}
	if len(in.Model) == 0 {
		in.Model = json.RawMessage(`{"providerID":"fakeprov","id":"fake-small"}`)
	}
	s.db.Sessions[in.ID] = &in
	s.publish("session.created", map[string]any{"sessionID": in.ID, "parentID": in.ParentID})
	if err := s.save(); err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)
		return
	}
	writeData(w, &in)
}

func (s *openCodeServer) message(w http.ResponseWriter, req *http.Request, id string, synthetic bool) {
	session := s.db.Sessions[id]
	if session == nil {
		http.NotFound(w, req)
		return
	}
	var in struct {
		OpenCodeMessage
		Resume   bool   `json:"resume"`
		Delivery string `json:"delivery"`
	}
	if err := json.NewDecoder(req.Body).Decode(&in); err != nil || !strings.HasPrefix(in.ID, "msg") {
		http.Error(w, "bad message", http.StatusBadRequest)
		return
	}
	if s.holds(session, in.ID) {
		writeData(w, map[string]string{"id": in.ID})
		return
	}
	m := in.OpenCodeMessage
	m.Synthetic, m.Type = synthetic, "user"
	if synthetic {
		m.Type = "synthetic"
	}
	if !in.Resume {
		m.Created = s.live.now()
		session.Messages = append(session.Messages, m)
		if err := s.save(); err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)
			return
		}
		writeData(w, map[string]string{"id": in.ID})
		return
	}
	s.take(id, m, in.Delivery)
	writeData(w, map[string]string{"id": in.ID})
}

// runOpenCodeTUI is OpenCode's interface attached to a server: it shows a conversation and reports each screen to
// the view observer's socket with its launch, as attn's bundled observer does. It prints the executable it runs as and
// where it reports, and keeps each line typed into it in $XDG_STATE_HOME/opencode/prompt-history.jsonl when
// XDG_STATE_HOME is set, as OpenCode keeps its prompt history in its state folder. A line typed into it moves it: fork,
// child, home, open <id>, delete (the conversation it shows) or exit; or acts as its user: prompt <text>, approve,
// reject, answer, release or interrupt.
func runOpenCodeTUI(args []string) int {
	var server, session string
	for i := 0; i+1 < len(args); i++ {
		switch args[i] {
		case "--server":
			server = args[i+1]
		case "--session":
			session = args[i+1]
		}
	}
	if server == "" {
		fmt.Fprintln(os.Stderr, "fake opencode: run as an attached interface, opencode --server URL")
		return 2
	}
	t := &openCodeTUI{server: server, password: os.Getenv("OPENCODE_SERVER_PASSWORD"), socket: os.Getenv("ATTN_OPENCODE_VIEW"), launch: os.Getenv("ATTN_OPENCODE_LAUNCH")}
	fmt.Printf("opencode runs as %s\r\n", os.Args[0])
	fmt.Printf("opencode reports to %s as launch %s.\r\n", t.socket, t.launch)
	if boot, err := t.boot(); err == nil {
		fmt.Printf("opencode attached to server boot %d\r\n", boot)
	}
	t.show(session)
	go t.follow()
	lines := bufio.NewScanner(os.Stdin)
	for lines.Scan() {
		keepPrompt(lines.Text())
		command, arg, _ := strings.Cut(strings.TrimSpace(lines.Text()), " ")
		switch command {
		case "fork", "child":
			next := fmt.Sprintf("ses_fake%s%d", command, time.Now().UnixNano())
			body := map[string]any{"id": next, "location": map[string]string{"directory": "."}}
			if command == "fork" {
				body["fork"] = openCodeFork{SessionID: t.current()}
			} else {
				body["parentID"] = t.current()
			}
			if err := t.call(http.MethodPost, "/api/session", body); err != nil {
				fmt.Printf("fake opencode: %s: %v\r\n", command, err)
				continue
			}
			t.show(next)
		case "prompt":
			if err := t.call(http.MethodPost, "/api/session/"+t.current()+"/prompt", map[string]any{"id": fmt.Sprintf("msg_tui%d", time.Now().UnixNano()), "text": arg, "resume": true}); err != nil {
				fmt.Printf("fake opencode: prompt: %v\r\n", err)
			}
		case "approve", "reject", "answer":
			if err := t.call(http.MethodPost, "/api/fake/answer", map[string]string{"decision": command}); err != nil {
				fmt.Printf("fake opencode: %s: %v\r\n", command, err)
			}
		case "release":
			if err := t.call(http.MethodPost, "/api/fake/release", map[string]any{}); err != nil {
				fmt.Printf("fake opencode: release: %v\r\n", err)
			}
		case "interrupt":
			if err := t.call(http.MethodPost, "/api/session/"+t.current()+"/interrupt", map[string]any{}); err != nil {
				fmt.Printf("fake opencode: interrupt: %v\r\n", err)
			}
		case "reload":
			if err := t.call(http.MethodPost, "/api/location/reload", map[string]any{}); err != nil {
				fmt.Printf("fake opencode: reload: %v\r\n", err)
			}
		case "home":
			t.show("")
		case "delete":
			if err := t.call(http.MethodDelete, "/api/session/"+t.current(), nil); err != nil {
				fmt.Printf("fake opencode: delete: %v\r\n", err)
				continue
			}
			t.show("")
		case "open":
			t.show(arg)
		case "exit":
			return 0
		}
	}
	return 0
}

type openCodeTUI struct {
	server   string
	password string
	socket   string
	launch   string
	mu       sync.Mutex
	shows    string
	ends     int
}

// follow prints what the server reports of the conversation the interface shows, as OpenCode's own interface shows
// a turn's end and an approval it asks for.
func (t *openCodeTUI) follow() {
	req, err := http.NewRequest(http.MethodGet, strings.TrimRight(t.server, "/")+"/api/event", nil)
	if err != nil {
		return
	}
	req.SetBasicAuth("opencode", t.password)
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		fmt.Printf("fake opencode: follow the server: %v\r\n", err)
		return
	}
	defer resp.Body.Close()
	fmt.Print("opencode follows the server\r\n")
	lines := bufio.NewScanner(resp.Body)
	lines.Buffer(make([]byte, 64<<10), 16<<20)
	for lines.Scan() {
		data, ok := strings.CutPrefix(lines.Text(), "data: ")
		if !ok {
			continue
		}
		var e struct {
			Type string
			Data struct {
				SessionID string   `json:"sessionID"`
				Resources []string `json:"resources"`
				Text      string   `json:"text"`
			}
		}
		if json.Unmarshal([]byte(data), &e) != nil {
			continue
		}
		t.mu.Lock()
		shown := e.Data.SessionID == t.shows
		if outcome, ended := strings.CutPrefix(e.Type, "session.execution."); ended && shown {
			if outcome != "started" {
				t.ends++
			}
			fmt.Printf("opencode turn %d %s\r\n", t.ends+map[bool]int{true: 1}[outcome == "started"], outcome)
		}
		if e.Type == "permission.asked" {
			fmt.Printf("opencode asks %s\r\n", strings.Join(e.Data.Resources, " "))
		}
		if e.Type == "session.text.ended" && shown {
			for _, line := range strings.Split(strings.TrimSpace(e.Data.Text), "\n") {
				fmt.Printf("opencode said: %s\r\n", line)
			}
		}
		t.mu.Unlock()
	}
}

func (t *openCodeTUI) current() string {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.shows
}

func keepPrompt(line string) {
	state := os.Getenv("XDG_STATE_HOME")
	if state == "" {
		return
	}
	dir := filepath.Join(state, "opencode")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return
	}
	history, err := os.OpenFile(filepath.Join(dir, "prompt-history.jsonl"), os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		return
	}
	defer history.Close()
	entry, _ := json.Marshal(map[string]string{"input": strings.TrimSpace(line)})
	_, _ = history.Write(append(entry, '\n'))
}

func (t *openCodeTUI) show(session string) {
	t.mu.Lock()
	t.shows = session
	t.mu.Unlock()
	if session != "" {
		fmt.Printf("opencode session %s\r\n", session)
	} else {
		fmt.Print("opencode home\r\n")
	}
	if t.socket == "" {
		return
	}
	if _, err := ReportOpenCodeRoute(t.socket, t.launch, session); err != nil {
		fmt.Printf("fake opencode: report %s: %v\r\n", filepath.Base(t.socket), err)
	}
}

// ReportOpenCodeRoute reports to a view observer's socket, as launch, that OpenCode's interface shows session, or its
// home screen for "", and answers the HTTP status attn gave.
func ReportOpenCodeRoute(socket, launch, session string) (int, error) {
	route := map[string]string{"type": "home"}
	if session != "" {
		route = map[string]string{"type": "session", "sessionID": session}
	}
	body, _ := json.Marshal(route)
	client := http.Client{Transport: &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
		return (&net.Dialer{}).DialContext(ctx, "unix", socket)
	}}}
	req, err := http.NewRequest(http.MethodPost, "http://observer/route", bytes.NewReader(body))
	if err != nil {
		return 0, err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("X-Attn-Launch", launch)
	resp, err := client.Do(req)
	if err != nil {
		return 0, err
	}
	_ = resp.Body.Close()
	return resp.StatusCode, nil
}

func (t *openCodeTUI) boot() (int, error) {
	req, err := http.NewRequest(http.MethodGet, strings.TrimRight(t.server, "/")+"/api/fake/boot", nil)
	if err != nil {
		return 0, err
	}
	req.SetBasicAuth("opencode", t.password)
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return 0, err
	}
	defer resp.Body.Close()
	var out struct{ Data int }
	return out.Data, json.NewDecoder(resp.Body).Decode(&out)
}

func (t *openCodeTUI) call(method, path string, body any) error {
	data, _ := json.Marshal(body)
	req, err := http.NewRequest(method, strings.TrimRight(t.server, "/")+path, bytes.NewReader(data))
	if err != nil {
		return err
	}
	req.SetBasicAuth("opencode", t.password)
	req.Header.Set("Content-Type", "application/json")
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode/100 != 2 {
		return fmt.Errorf("HTTP %d", resp.StatusCode)
	}
	return nil
}

const (
	openCodeGeneratingPipe = ".generating"
	openCodeAskingPipe     = ".asking"
)

// OpenCodeGenerating returns a channel that closes once the fake OpenCode server keeping the database at path is next
// asked to generate.
func OpenCodeGenerating(t testing.TB, path string) <-chan struct{} {
	t.Helper()
	return openCodeSignal(t, path+openCodeGeneratingPipe)
}

// OpenCodeAsking returns a channel that closes once the fake OpenCode server keeping the database at path raises a
// permission request.
func OpenCodeAsking(t testing.TB, path string) <-chan struct{} {
	t.Helper()
	return openCodeSignal(t, path+openCodeAskingPipe)
}

func openCodeSignal(t testing.TB, fifo string) <-chan struct{} {
	t.Helper()
	if err := syscall.Mkfifo(fifo, 0o600); err != nil {
		t.Fatal(err)
	}
	signalled := make(chan struct{})
	go func() {
		defer close(signalled)
		if f, err := os.Open(fifo); err == nil {
			_, _ = f.Read(make([]byte, 1))
			_ = f.Close()
		}
		_ = os.Remove(fifo)
	}()
	return signalled
}

func (s *openCodeServer) signal(pipe string) {
	f, err := os.OpenFile(s.path+pipe, os.O_WRONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		return
	}
	_, _ = f.Write([]byte{1})
	_ = f.Close()
}

// AwaitOpenCodeServerGone waits for the fake OpenCode server that keeps the database at path to exit: each server holds
// a lock beside its database for as long as it runs.
func AwaitOpenCodeServerGone(t testing.TB, path string) {
	t.Helper()
	lock, err := os.OpenFile(path+".lock", os.O_RDWR|os.O_CREATE, 0o600)
	if err != nil {
		t.Fatal(err)
	}
	defer lock.Close()
	gone := make(chan error, 1)
	go func() { gone <- syscall.Flock(int(lock.Fd()), syscall.LOCK_EX) }()
	select {
	case err := <-gone:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(HangGuard):
		t.Fatalf("the OpenCode server of %s still runs after %s", path, HangGuard)
	}
}

func (s *openCodeServer) patch(w http.ResponseWriter, req *http.Request, id string) {
	session := s.db.Sessions[id]
	if session == nil {
		http.NotFound(w, req)
		return
	}
	var in struct {
		Permissions json.RawMessage `json:"permissions"`
		Archived    *bool           `json:"archived"`
	}
	if err := json.NewDecoder(req.Body).Decode(&in); err != nil {
		http.Error(w, "bad session", http.StatusBadRequest)
		return
	}
	if in.Permissions != nil {
		session.Permissions = in.Permissions
	}
	if in.Archived != nil {
		session.Archived = *in.Archived
	}
	if err := s.save(); err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)
		return
	}
	writeData(w, session)
}

// generate answers a prompt from a conversation's context, as OpenCode's session generate does, and follows the
// prompt's last line: slow publishes fake.generate.started and waits until the caller leaves or the test releases it, fail refuses as a provider refusing
// the key, anything else answers "answer: <line>". Each answer spends 100 input, 20 cache read, 5 cache write and 10
// output tokens and $0.01.
func (s *openCodeServer) generate(w http.ResponseWriter, req *http.Request, id string) {
	session := s.db.Sessions[id]
	if session == nil {
		http.NotFound(w, req)
		return
	}
	var in struct {
		Prompt string `json:"prompt"`
	}
	if err := json.NewDecoder(req.Body).Decode(&in); err != nil {
		http.Error(w, "bad generate", http.StatusBadRequest)
		return
	}
	call := OpenCodeGenerate{Session: id, Model: session.Model, Permissions: session.Permissions, Archived: session.Archived, Directory: session.Location.Directory, Prompt: in.Prompt, Outcome: "running"}
	for _, m := range session.Messages {
		call.Context = append(call.Context, m.Text)
	}
	s.db.Generated = append(s.db.Generated, call)
	index := len(s.db.Generated) - 1
	ended := func(outcome string) {
		s.db.Generated[index].Outcome = outcome
		_ = s.save()
	}
	_ = s.save()
	s.signal(openCodeGeneratingPipe)
	lines := strings.Split(strings.TrimSpace(in.Prompt), "\n")
	last := strings.TrimSpace(lines[len(lines)-1])
	var model struct{ ProviderID string }
	if json.Unmarshal(session.Model, &model) == nil && model.ProviderID == OpenCodeAccountModel.Provider && !slices.Contains(s.db.Accounts, model.ProviderID) {
		last = "fail"
	}
	switch last {
	case "slow":
		s.publish("fake.generate.started", map[string]string{"sessionID": id})
		release := make(chan struct{})
		s.live.held = append(s.live.held, release)
		cancelled := s.unlocked(func() string {
			select {
			case <-req.Context().Done():
				return "cancelled"
			case <-release:
				return ""
			}
		})
		if cancelled != "" {
			ended(cancelled)
			return
		}
		fallthrough
	default:
		ended("answered")
		writeData(w, map[string]any{"text": "answer: " + last, "cost": openCodeStepCost, "tokens": map[string]any{
			"input": openCodeStepInput, "output": openCodeStepOutput, "reasoning": 0, "cache": map[string]int{"read": 20, "write": 5},
		}})
	case "fail":
		ended("failed")
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusServiceUnavailable)
		_, _ = w.Write([]byte(`{"_tag":"ServiceUnavailableError","message":"Unauthorized","service":"session generation"}`))
	}
}

func readOpenCodeConfigModels() []OpenCodeModel {
	configHome := os.Getenv("XDG_CONFIG_HOME")
	if configHome == "" {
		return nil
	}
	raw, err := os.ReadFile(filepath.Join(configHome, "opencode", "opencode.json"))
	if err != nil {
		return nil
	}
	var cfg struct {
		Provider map[string]struct {
			Models map[string]struct {
				Name     string         `json:"name"`
				Variants map[string]any `json:"variants"`
			} `json:"models"`
		} `json:"provider"`
	}
	if json.Unmarshal(raw, &cfg) != nil {
		return nil
	}
	var providers []string
	for id := range cfg.Provider {
		providers = append(providers, id)
	}
	slices.Sort(providers)
	var models []OpenCodeModel
	for _, providerID := range providers {
		p := cfg.Provider[providerID]
		var ids []string
		for id := range p.Models {
			ids = append(ids, id)
		}
		slices.Sort(ids)
		for _, id := range ids {
			m := p.Models[id]
			name := m.Name
			if name == "" {
				name = id
			}
			var variants []string
			for v := range m.Variants {
				variants = append(variants, v)
			}
			slices.Sort(variants)
			models = append(models, OpenCodeModel{Provider: providerID, ID: id, Name: name, Family: id, Variants: variants})
		}
	}
	return models
}
