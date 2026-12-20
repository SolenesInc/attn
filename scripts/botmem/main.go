package main

import (
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/botmemspike"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/protocol"
	"nhooyr.io/websocket"
)

type saveRequest struct {
	Dir      string `json:"dir"`
	Chat     string `json:"chat"`
	Fact     string `json:"fact"`
	Quote    string `json:"quote"`
	Replaces string `json:"replaces"`
}

type saveReply struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

func main() {
	if len(os.Args) > 2 && os.Args[1] == "serve" {
		serve(os.Args[2])
		return
	}
	fs := flag.NewFlagSet("remember", flag.ExitOnError)
	fact := fs.String("fact", "", "the fact, at most 500 characters")
	quote := fs.String("quote", "", "the user's exact words the fact rests on")
	replaces := fs.String("replaces", "", "the id of the fact this one replaces")
	fs.Parse(os.Args[1:])
	if *fact == "" && *quote == "" {
		f, q, err := parseInput(os.Stdin)
		if err != nil {
			fail(err)
		}
		*fact, *quote = f, q
	}
	self, err := os.Executable()
	if err != nil {
		fail(err)
	}
	chat, ok := strings.CutPrefix(os.Getenv("ATTN_TERMINAL_ID"), "chat/")
	if !ok || chat == "" {
		fail(errors.New("remember runs only inside the bot's chat"))
	}
	reply, err := send(saveRequest{Dir: filepath.Dir(self), Chat: chat, Fact: *fact, Quote: *quote, Replaces: *replaces})
	if err != nil {
		fail(err)
	}
	fmt.Println(reply.Message)
	os.Exit(reply.Code)
}

func parseInput(r io.Reader) (string, string, error) {
	data, err := io.ReadAll(r)
	if err != nil {
		return "", "", err
	}
	var fact, quote []string
	var into *[]string
	for _, line := range strings.Split(string(data), "\n") {
		switch {
		case strings.HasPrefix(line, "fact:"):
			into, line = &fact, strings.TrimPrefix(line, "fact:")
		case strings.HasPrefix(line, "quote:"):
			into, line = &quote, strings.TrimPrefix(line, "quote:")
		}
		if into != nil {
			*into = append(*into, line)
		}
	}
	return strings.TrimSpace(strings.Join(fact, "\n")), strings.TrimSpace(strings.Join(quote, "\n")), nil
}

func socketPath() string {
	if p := os.Getenv("BOTMEM_SOCKET"); p != "" {
		return p
	}
	fail(errors.New("BOTMEM_SOCKET is unset"))
	return ""
}

func send(req saveRequest) (saveReply, error) {
	client := http.Client{Timeout: 60 * time.Second, Transport: &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
		return (&net.Dialer{}).DialContext(ctx, "unix", socketPath())
	}}}
	body, _ := json.Marshal(req)
	resp, err := client.Post("http://remember/save", "application/json", strings.NewReader(string(body)))
	if err != nil {
		return saveReply{}, err
	}
	defer resp.Body.Close()
	var reply saveReply
	return reply, json.NewDecoder(resp.Body).Decode(&reply)
}

func serve(socket string) {
	os.Remove(socket)
	ln, err := net.Listen("unix", socket)
	if err != nil {
		fail(err)
	}
	var mu sync.Mutex
	fmt.Println("remember serving on", socket)
	http.Serve(ln, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var req saveRequest
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		mu.Lock()
		defer mu.Unlock()
		json.NewEncoder(w).Encode(save(req))
	}))
}

func save(req saveRequest) saveReply {
	store, ok := botmemspike.StoreDir(req.Dir)
	if !ok {
		return saveReply{2, "remember: this folder has no fact store"}
	}
	users, err := userMessages(req.Chat)
	if err != nil {
		return saveReply{2, "remember: " + err.Error()}
	}
	f, err := botmemspike.Save(store, req.Chat, users, req.Fact, req.Quote, req.Replaces, time.Now())
	logAttempt(store, req, f, err)
	var refusal botmemspike.Refusal
	switch {
	case errors.As(err, &refusal):
		return saveReply{1, refusal.Message}
	case err != nil:
		return saveReply{2, "remember: " + err.Error()}
	case f.Replaces != "":
		return saveReply{0, fmt.Sprintf("Saved %s. %s is kept and marked replaced by %s.", f.ID, f.Replaces, f.ID)}
	}
	return saveReply{0, fmt.Sprintf("Saved %s.", f.ID)}
}

func logAttempt(store string, req saveRequest, f botmemspike.Fact, err error) {
	entry := map[string]any{"at": time.Now().UTC().Format(time.RFC3339Nano), "chat": req.Chat, "fact": req.Fact, "quote": req.Quote, "replaces": req.Replaces}
	var refusal botmemspike.Refusal
	switch {
	case errors.As(err, &refusal):
		entry["refused"], entry["message"] = refusal.Reason, refusal.Message
	case err != nil:
		entry["error"] = err.Error()
	default:
		entry["saved"] = f.ID
	}
	line, _ := json.Marshal(entry)
	out, ferr := os.OpenFile(botmemspike.AttemptsPath(store), os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o644)
	if ferr != nil {
		return
	}
	defer out.Close()
	out.Write(append(line, '\n'))
}

func fail(err error) {
	fmt.Fprintln(os.Stderr, "remember:", err)
	os.Exit(2)
}

func wsURL() string {
	if u := strings.TrimSpace(os.Getenv("ATTN_WS_URL")); u != "" {
		return u
	}
	instance := strings.ToLower(strings.TrimSpace(os.Getenv("ATTN_INSTANCE")))
	if instance == "" || instance == "default" {
		fail(errors.New("remember runs only on a named test instance (ATTN_INSTANCE is unset)"))
	}
	return "ws://localhost:" + config.WSPortForInstance(instance) + "/ws"
}

func userMessages(chat string) ([]string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	conn, _, err := websocket.Dial(ctx, wsURL(), nil)
	if err != nil {
		return nil, err
	}
	conn.SetReadLimit(64 << 20)
	defer conn.Close(websocket.StatusNormalClosure, "")
	hello, _ := json.Marshal(map[string]any{"cmd": "client_hello", "client_kind": "wsctl", "version": "protocol-" + protocol.ProtocolVersion, "capabilities": []string{}, "client_token": config.ClientToken()})
	if err := conn.Write(ctx, websocket.MessageText, hello); err != nil {
		return nil, err
	}
	for {
		_, data, err := conn.Read(ctx)
		if err != nil {
			return nil, err
		}
		var ev struct {
			Event string `json:"event"`
		}
		if json.Unmarshal(data, &ev) == nil && ev.Event == protocol.EventInitialState {
			break
		}
	}
	request, limit := fmt.Sprintf("remember-%d", time.Now().UnixNano()), 100000
	body, _ := json.Marshal(protocol.ChatRowsMessage{Cmd: protocol.CmdChatRows, SessionID: protocol.SessionID(chat), RequestID: &request, Limit: &limit})
	if err := conn.Write(ctx, websocket.MessageText, body); err != nil {
		return nil, err
	}
	for {
		kind, data, err := conn.Read(ctx)
		if err != nil {
			return nil, err
		}
		if kind != websocket.MessageBinary {
			continue
		}
		frame, err := protocol.DecodeChatRowsFrame(data)
		if err != nil || frame.RequestID != request {
			continue
		}
		page, err := courier.Inflate(frame.Page)
		if err != nil {
			return nil, err
		}
		var rows struct {
			Rows []struct {
				Tag  string `json:"_tag"`
				Text string `json:"text"`
			} `json:"rows"`
		}
		if err := json.Unmarshal(page, &rows); err != nil {
			return nil, err
		}
		var users []string
		for _, r := range rows.Rows {
			if r.Tag == "user" {
				users = append(users, r.Text)
			}
		}
		return users, nil
	}
}
