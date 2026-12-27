package fakeagent

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"
)

// acpMessage is a message that a scripted ACP agent remembers, a line of its session's file.
type acpMessage struct {
	Type string `json:"type"`
	ID   string `json:"id"`
	Said string `json:"said,omitempty"`
}

// piSessionMap is ~/.pi/pi-acp/session-map.json, in which pi-acp 0.0.36 names the file of each session.
type piSessionMap struct {
	Version  int                         `json:"version"`
	Sessions map[string]piSessionInAFile `json:"sessions"`
}

type piSessionInAFile struct {
	SessionID   string `json:"sessionId"`
	SessionFile string `json:"sessionFile"`
}

func acpSessionPath(name, session string) string {
	if name != PiACPAgentName {
		return filepath.Join(programDir(), "acp-session-"+filepath.Base(session)+".jsonl")
	}
	return filepath.Join(os.Getenv("HOME"), ".pi", "agent", "sessions", session+".jsonl")
}

// keepSession starts the file of a session that the agent made. Pi's is found through its map.
func keepSession(name, session string) {
	path := acpSessionPath(name, session)
	writeSession(path, nil)
	if name != PiACPAgentName {
		return
	}
	at := filepath.Join(os.Getenv("HOME"), ".pi", "pi-acp", "session-map.json")
	known := piSessionMap{Version: 1, Sessions: map[string]piSessionInAFile{}}
	if data, err := os.ReadFile(at); err == nil {
		_ = json.Unmarshal(data, &known)
	}
	known.Sessions[session] = piSessionInAFile{SessionID: session, SessionFile: path}
	data, err := json.Marshal(known)
	if err != nil {
		panic(err)
	}
	mustWriteAgentFile(at, data)
}

func mustWriteAgentFile(path string, data []byte) {
	err := os.MkdirAll(filepath.Dir(path), 0o700)
	if err == nil {
		err = os.WriteFile(path, data, 0o600)
	}
	if err != nil {
		panic(err)
	}
}

func readSession(path string) []acpMessage {
	data, _ := os.ReadFile(path)
	var messages []acpMessage
	lines := bufio.NewScanner(bytes.NewReader(data))
	for lines.Scan() {
		var m acpMessage
		if json.Unmarshal(lines.Bytes(), &m) == nil {
			messages = append(messages, m)
		}
	}
	return messages
}

func writeSession(path string, messages []acpMessage) {
	var data []byte
	for _, m := range messages {
		line, err := json.Marshal(m)
		if err != nil {
			panic(err)
		}
		data = append(append(data, line...), '\n')
	}
	mustWriteAgentFile(path, data)
}

func newMessageID(kind string) string {
	return kind + "_" + strconv.FormatInt(time.Now().UnixNano(), 36)
}

func (a *scriptedACP) hear(session, kind, said string) acpMessage {
	path := acpSessionPath(a.name, session)
	m := acpMessage{Type: kind, ID: newMessageID("msg"), Said: said}
	writeSession(path, append(readSession(path), m))
	return m
}

func (a *scriptedACP) remembers(session string) []string {
	var said []string
	for _, m := range readSession(acpSessionPath(a.name, session)) {
		said = append(said, m.Type+": "+m.Said)
	}
	return said
}

// compacts says whether the words are the command that compacts. OpenCode 2.4.5 also takes words after it (probe on seed
// s-mdzahy).
func (a *scriptedACP) compacts(words string) bool {
	return words == "/compact" || a.name == OpenCodeACPAgentName && strings.HasPrefix(words, "/compact ")
}

// begins remembers a prompt. The fake codex-acp first names the place before it, unless it is a command, the session's first
// or the first after a session/resume, as codex-acp 2.17.0 with codex 0.179.0 did. The fake OpenCode keeps the command that
// compacts as a compaction and not a prompt, as OpenCode 2.4.5 did (probes on seed s-mdzahy).
func (a *scriptedACP) begins(session, said string) {
	if a.name == CodexACPAgentName && strings.HasPrefix(said, "/") {
		return
	}
	first := len(readSession(acpSessionPath(a.name, session))) == 0
	kind := "user"
	if a.name == OpenCodeACPAgentName && a.compacts(said) {
		kind = "compaction"
	}
	turn := a.hear(session, kind, said)
	unplaced := a.unplaced
	a.unplaced = false
	if a.name != CodexACPAgentName || !a.rewinds || first || unplaced {
		return
	}
	a.update(session, map[string]any{"sessionUpdate": "cursor_update", "cursorId": "before:" + turn.ID, "capabilities": map[string]any{"fork": map[string]any{}, "rewind": map[string]any{}}})
}

// rewind cuts a session at a cursor, and refuses one that it does not hold in the words of codex-acp 2.17.0.
func (a *scriptedACP) rewind(l acpLine) {
	var p struct {
		SessionID string `json:"sessionId"`
		CursorID  string `json:"cursorId"`
	}
	_ = json.Unmarshal(l.Params, &p)
	a.tell(ACPRead{Method: l.Method, Text: p.CursorID, Session: p.SessionID})
	path := acpSessionPath(a.name, p.SessionID)
	messages := readSession(path)
	at := slices.IndexFunc(messages, func(m acpMessage) bool { return "before:"+m.ID == p.CursorID })
	if at < 0 {
		message := fmt.Sprintf("Invalid params: Cursor %s is not in session %s. Use a cursorId from a cursor_update of the session", p.CursorID, p.SessionID)
		a.send(map[string]any{"jsonrpc": "2.0", "id": l.ID, "error": map[string]any{"code": -32602, "message": message}})
		return
	}
	writeSession(path, messages[:at])
	a.reply(l.ID, map[string]any{})
}

// runOpenCodeAPI answers opencode api --standalone get and post as OpenCode 2.4.5 did (probe on seed s-mdzahy): the messages
// of a session, newest first, a page at a time, and a copy of it that ends before a message, in which each has a new id. The
// copy also gets a notice that it is one, unless the config takes that plugin out.
func runOpenCodeAPI(args []string) int {
	refused := func(message string) int {
		fmt.Printf("{\"_tag\":\"MessageNotFoundError\",\"message\":%q}\n", message)
		fmt.Fprintln(os.Stderr, "HTTP 404 Not Found")
		return 1
	}
	if len(args) < 3 || args[0] != "--standalone" {
		return refused("want --standalone, a method and a path")
	}
	at, err := url.Parse(args[2])
	if err != nil {
		return refused(err.Error())
	}
	session, what, _ := strings.Cut(strings.TrimPrefix(at.Path, "/api/session/"), "/")
	messages := readSession(acpSessionPath(OpenCodeACPAgentName, session))
	answer := func(data map[string]any) int {
		_ = json.NewEncoder(os.Stdout).Encode(data)
		return 0
	}
	switch args[1] + " " + what {
	case "get message":
		const page = 2
		slices.Reverse(messages)
		from, _ := strconv.Atoi(at.Query().Get("cursor"))
		to := min(from+page, len(messages))
		cursor := map[string]any{}
		if to < len(messages) {
			cursor["next"] = strconv.Itoa(to)
		}
		return answer(map[string]any{"data": messages[from:to], "cursor": cursor})
	case "post fork":
		var body struct {
			Before string `json:"before"`
		}
		if err := json.Unmarshal([]byte(args[len(args)-1]), &body); err != nil {
			return refused(err.Error())
		}
		if body.Before != "" {
			before := slices.IndexFunc(messages, func(m acpMessage) bool { return m.ID == body.Before })
			if before < 0 {
				return refused("Message not found: " + body.Before)
			}
			messages = messages[:before]
		}
		fork := newMessageID("ses")
		for i := range messages {
			messages[i].ID = fork + "_" + strconv.Itoa(i)
		}
		if !strings.Contains(os.Getenv("OPENCODE_CONFIG_CONTENT"), `"-opencode.fork-notice"`) {
			messages = append(messages, acpMessage{Type: "synthetic", ID: "msg_fork_notice_" + fork, Said: "<fork-notice>"})
		}
		writeSession(acpSessionPath(OpenCodeACPAgentName, fork), messages)
		return answer(map[string]any{"data": map[string]any{"id": fork}})
	}
	return refused("no " + args[1] + " " + what)
}
