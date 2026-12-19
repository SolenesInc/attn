package main

import (
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/botmemspike"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/protocol"
	"nhooyr.io/websocket"
)

func main() {
	fs := flag.NewFlagSet("remember", flag.ExitOnError)
	fact := fs.String("fact", "", "the fact, at most 500 characters")
	quote := fs.String("quote", "", "the user's exact words the fact rests on")
	replaces := fs.String("replaces", "", "the id of the fact this one replaces")
	dir := fs.String("dir", "", "the bot's folder (default: the folder of this command)")
	fs.Parse(os.Args[1:])
	if *dir == "" {
		self, err := os.Executable()
		if err != nil {
			fail(err)
		}
		*dir = filepath.Dir(self)
	}
	chat, ok := strings.CutPrefix(os.Getenv("ATTN_TERMINAL_ID"), "chat/")
	if !ok || chat == "" {
		fail(errors.New("remember runs only inside the bot's chat"))
	}
	users, err := userMessages(chat)
	if err != nil {
		fail(err)
	}
	f, err := botmemspike.Save(*dir, chat, users, *fact, *quote, *replaces, time.Now())
	logAttempt(*dir, chat, *fact, *quote, *replaces, f, err)
	var refusal botmemspike.Refusal
	if errors.As(err, &refusal) {
		fmt.Println(refusal.Message)
		os.Exit(1)
	}
	if err != nil {
		fail(err)
	}
	if f.Replaces != "" {
		fmt.Printf("Saved %s. %s is kept and marked replaced by %s.\n", f.ID, f.Replaces, f.ID)
		return
	}
	fmt.Printf("Saved %s.\n", f.ID)
}

func logAttempt(dir, chat, fact, quote, replaces string, f botmemspike.Fact, err error) {
	entry := map[string]any{"at": time.Now().UTC().Format(time.RFC3339Nano), "chat": chat, "fact": fact, "quote": quote, "replaces": replaces}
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
	out, ferr := os.OpenFile(filepath.Join(dir, ".bot", "attempts.jsonl"), os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o644)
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
