package main

import (
	"bufio"
	"context"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"nhooyr.io/websocket"
)

const defaultWSURL = "ws://localhost:29849/ws"

var clientProfile = os.Getenv("WSCTL_PROFILE")

func main() {
	if len(os.Args) < 2 {
		usage()
		os.Exit(2)
	}
	cmd := os.Args[1]
	args := os.Args[2:]
	fmt.Fprintf(os.Stderr, "[wsctl → %s]\n", wsURL())

	var err error
	switch cmd {
	case "add-session":
		err = addSession(args)
	case "rm-session":
		err = rmSession(args)
	case "kill-session":
		err = killSession(args)
	case "screen":
		err = screen(args)
	case "input":
		err = input(args)
	case "attach":
		err = attach(args)
	case "outposts":
		err = outposts(args)
	case "list":
		err = list(args)
	case "refresh-prs":
		err = refreshPRs(args)
	case "seed-continuation":
		err = seedContinuation(args)
	case "seed-resume":
		err = seedResume(args)
	case "request":
		err = request(args)
	case "send":
		err = sendCommand(args)
	case "presence":
		err = presenceReports()
	case "chat":
		err = chat(args)
	case "chat-rows":
		err = chatRows(args)
	case "live-doc":
		err = liveDoc(args)
	case "-h", "--help", "help":
		usage()
		return
	default:
		fmt.Fprintf(os.Stderr, "unknown command: %s\n\n", cmd)
		usage()
		os.Exit(2)
	}
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}
}

func usage() {
	fmt.Fprintf(os.Stderr, `wsctl — dev helper for driving the attn daemon over WebSocket.

URL: %s (ATTN_WS_URL > ATTN_INSTANCE-derived port > dev; prod needs an explicit ATTN_WS_URL)
Profile: the most recently used one, unless WSCTL_PROFILE names another by id. The daemon refuses a command on another profile's sessions.

Commands:
  add-session --cwd D [--host OUTPOST] [--profile P] [--place | --ask A [--ask-command N]] [--agent claude] [--model M] [--effort E] [--label L] [--initial-prompt-file P] [--typed T] [--yolo] [--id I] [--cols 80] [--rows 24] [--watch-launch]
  rm-session --id I
  kill-session --id I [--reload]
  screen --id I                       (for screen, input and attach, I is a session id or a terminal id from list's terminal_bindings)
  input --id I --text T [--enter]
  attach --id I --cols C --rows R [--text T] [--enter]   (a second client, such as a phone: asks for that size, types, and stays attached until interrupted)
  list
  refresh-prs
  seed-continuation --seed S   (what a seed's page offers: Resume, Handover)
  seed-resume --seed S         (the seed page's Resume)
  request --json PAYLOAD --event EVENT [--timeout 30s]   (prints the EVENT reply carrying PAYLOAD's request_id)
  send --json PAYLOAD                 (sends a command that has no reply)
  live-doc --path P                   (opens the Notebook document at P, relative to the Notebook, as a client of its own, and prints its snapshot, whose client names that client, and each live_doc_ops and live_doc_refused addressed to it as a JSON line until interrupted; each stdin line is a command sent as that client, with doc and client filled in, such as {"cmd":"live_doc_refine","suggestion":"s1","base":3,"start":0,"end":12,"action":"tighten"})
  presence                            (an app's connection: sends each stdin line as set_client_presence, such as {"visible":true,"system_idle_seconds":0}, and stays connected until stdin closes)
  chat --session S [--courier C] [--resume N] [--count 1] [--quiet-from N] [--quiet-for D] [--timeout 60s]
                                      (opens a courier for a chat: prints each message's bytes on the wire and inflated, acknowledges it unless quiet, and ends after count messages or courier_ended)
  chat-rows --session S [--from N] [--to N] [--limit N] [--work W] [--out FILE] [--timeout 60s]
                                      (reads a chat's rows: prints the reply's bytes on the wire and inflated, and writes the inflated page to FILE)
  outposts [--add NAME --destination SSH_DESTINATION | --remove ID | --repair ID | --update ID] [--until STATE | --watch]
`, wsURL())
}

func wsURL() string {
	return resolveWSURL(os.Getenv("ATTN_WS_URL"), os.Getenv("ATTN_INSTANCE"))
}

func resolveWSURL(explicitURL, instance string) string {
	if u := strings.TrimSpace(explicitURL); u != "" {
		return u
	}
	p := strings.ToLower(strings.TrimSpace(instance))
	if p != "" && p != "default" {
		return "ws://localhost:" + config.WSPortForInstance(p) + "/ws"
	}
	return defaultWSURL
}

// printLaunch prints a broadcast that carries the session, with its launch's steps or "none".
func printLaunch(ev map[string]any, sessionID string) {
	session, _ := ev["session"].(map[string]any)
	if session == nil || session["id"] != sessionID {
		return
	}
	launch, _ := session["launch"].(map[string]any)
	if launch == nil {
		fmt.Printf("%s: state=%v launch=none\n", ev["event"], session["state"])
		return
	}
	steps, _ := launch["steps"].([]any)
	parts := make([]string, 0, len(steps))
	for _, raw := range steps {
		step, _ := raw.(map[string]any)
		part := fmt.Sprintf("%v %q %v", step["kind"], step["label"], step["state"])
		if failure, ok := step["error"].(string); ok {
			part += " (" + failure + ")"
		}
		parts = append(parts, part)
	}
	fmt.Printf("%s: state=%v launch=[%s]\n", ev["event"], session["state"], strings.Join(parts, "; "))
}

func addSession(args []string) error {
	fs := flag.NewFlagSet("add-session", flag.ExitOnError)
	fs.StringVar(&clientProfile, "profile", clientProfile, "owning profile id (defaults to WSCTL_PROFILE, then the daemon's selected profile)")
	place := fs.Bool("place", false, "place the session on the profile's current desktop beside its active pane")
	ask := fs.String("ask", "", "the ask that holds the terminal, as an ask's Run places it")
	askCommand := fs.Int("ask-command", 0, "the block of --ask to run, numbered from 1, as its Run sends it (the home places it, so --cwd is not sent)")
	cwd := fs.String("cwd", "", "session working directory (required)")
	host := fs.String("host", "", "outpost name or id to run the terminal on (defaults to the home's machine)")
	agent := fs.String("agent", "claude", "agent: claude | codex | opencode | shell")
	model := fs.String("model", "", "model the agent launches on, as the harness's catalog names it")
	effort := fs.String("effort", "", "effort the agent launches at")
	chat := fs.Bool("chat", false, "start the agent in a chat in place of a terminal")
	label := fs.String("label", "", "session label (defaults to dir basename)")
	initialPromptFile := fs.String("initial-prompt-file", "", "file containing the initial agent prompt")
	typed := fs.String("typed", "", "text a shell holds at its first prompt, never run (agent shell only)")
	yolo := fs.Bool("yolo", false, "launch with agent approval prompts bypassed")
	id := fs.String("id", "", "session id (defaults to a generated one)")
	cols := fs.Int("cols", 80, "initial PTY cols")
	rows := fs.Int("rows", 24, "initial PTY rows")
	watchLaunch := fs.Bool("watch-launch", false, "print the session's launch steps from each broadcast until spawn_result")
	fs.Parse(args)

	if *cwd == "" {
		return errors.New("--cwd is required")
	}
	abs, err := filepath.Abs(*cwd)
	if err != nil {
		return err
	}
	sessID := *id
	if sessID == "" {
		sessID = newUUID()
	}

	msg := map[string]any{
		"cmd":        "spawn_session",
		"id":         sessID,
		"cwd":        abs,
		"profile_id": clientProfile,
		"agent":      *agent,
		"cols":       *cols,
		"rows":       *rows,
	}
	if *host != "" {
		msg["host"] = *host
	}
	if *chat {
		msg["kind"] = "chat"
	}
	if *place {
		msg["placement"] = map[string]any{}
	}
	if *ask != "" {
		msg["placement"] = map[string]any{"ask_id": *ask}
	}
	if *askCommand > 0 {
		msg["placement"] = map[string]any{"ask_id": *ask, "ask_command": *askCommand}
		msg["cwd"] = ""
	}
	if *label != "" {
		msg["label"] = *label
	}
	if *initialPromptFile != "" {
		content, err := os.ReadFile(*initialPromptFile)
		if err != nil {
			return fmt.Errorf("read initial prompt file: %w", err)
		}
		msg["initial_prompt"] = string(content)
	}
	if *typed != "" {
		msg["typed"] = *typed
	}
	if *yolo {
		msg["yolo_mode"] = true
	}
	if *model != "" {
		msg["model"] = *model
	}
	if *effort != "" {
		msg["effort"] = *effort
	}

	var observe func(map[string]any)
	if *watchLaunch {
		observe = func(ev map[string]any) { printLaunch(ev, sessID) }
	}
	resp, err := sendAndWatch(func(initial []byte) (map[string]any, error) {
		if clientProfile != "" {
			return msg, nil
		}
		var state struct {
			SelectedProfileID string `json:"selected_profile_id"`
		}
		if err := json.Unmarshal(initial, &state); err != nil {
			return nil, fmt.Errorf("decode initial_state: %w", err)
		}
		msg["profile_id"] = state.SelectedProfileID
		return msg, nil
	}, "spawn_result", func(ev map[string]any) bool { return ev["id"] == sessID }, observe, 30*time.Second)
	if err != nil {
		return err
	}
	if resp != nil {
		success, _ := resp["success"].(bool)
		if !success {
			errMsg, _ := resp["error"].(string)
			return fmt.Errorf("daemon rejected spawn: %s", errMsg)
		}
	}
	fmt.Printf("session spawned: id=%s profile=%s agent=%s cwd=%s\n", sessID, msg["profile_id"], *agent, abs)
	return nil
}

func rmSession(args []string) error {
	fs := flag.NewFlagSet("rm-session", flag.ExitOnError)
	id := fs.String("id", "", "session id (required)")
	fs.Parse(args)
	if *id == "" {
		return errors.New("--id is required")
	}
	msg := map[string]any{
		"cmd": "unregister",
		"id":  *id,
	}
	if err := send(msg); err != nil {
		return err
	}
	fmt.Printf("session removed: id=%s\n", *id)
	return nil
}

func killSession(args []string) error {
	fs := flag.NewFlagSet("kill-session", flag.ExitOnError)
	id := fs.String("id", "", "session id (required)")
	reload := fs.Bool("reload", false, "mark the kill as the first half of an in-place reload")
	fs.Parse(args)
	if *id == "" {
		return errors.New("--id is required")
	}
	msg := map[string]any{
		"cmd": "kill_session",
		"id":  *id,
	}
	if *reload {
		msg["reload"] = true
	}
	if err := send(msg); err != nil {
		return err
	}
	fmt.Printf("session killed: id=%s reload=%t\n", *id, *reload)
	return nil
}

func screen(args []string) error {
	fs := flag.NewFlagSet("screen", flag.ExitOnError)
	id := fs.String("id", "", "session or terminal id (required)")
	fs.Parse(args)
	if *id == "" {
		return errors.New("--id is required")
	}
	content, err := screenSnapshot(*id)
	if err != nil {
		return err
	}
	_, err = os.Stdout.Write(content)
	return err
}

func screenSnapshot(id string) ([]byte, error) {
	var terminal string
	resp, err := sendAndWaitMatch(func(initial []byte) (map[string]any, error) {
		var err error
		terminal, err = terminalOf(initial, id)
		return map[string]any{"cmd": protocol.CmdGetScreenSnapshot, "id": terminal}, err
	}, protocol.EventGetScreenSnapshotResult, func(ev map[string]any) bool { return ev["id"] == terminal }, 5*time.Second)
	if err != nil {
		return nil, err
	}
	if success, _ := resp["success"].(bool); !success {
		errMsg, _ := resp["error"].(string)
		return nil, fmt.Errorf("snapshot failed: %s", errMsg)
	}
	encoded, _ := resp["screen_snapshot"].(string)
	if encoded == "" {
		return nil, errors.New("snapshot contained no screen")
	}
	content, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil {
		return nil, fmt.Errorf("decode screen snapshot: %w", err)
	}
	return content, nil
}

func input(args []string) error {
	fs := flag.NewFlagSet("input", flag.ExitOnError)
	id := fs.String("id", "", "session or terminal id (required)")
	text := fs.String("text", "", "text to send")
	enter := fs.Bool("enter", false, "append carriage return")
	fs.Parse(args)
	if *id == "" {
		return errors.New("--id is required")
	}
	data := *text
	if *enter {
		data += "\r"
	}
	if data == "" {
		return errors.New("--text or --enter is required")
	}
	return sendResolved(func(initial []byte) (map[string]any, error) {
		terminal, err := terminalOf(initial, *id)
		return map[string]any{"cmd": protocol.CmdPtyInput, "id": terminal, "data": data, "source": "wsctl"}, err
	})
}

func terminalOf(initial []byte, id string) (string, error) {
	var state struct {
		TerminalBindings []protocol.TerminalBinding `json:"terminal_bindings"`
	}
	if err := json.Unmarshal(initial, &state); err != nil {
		return "", fmt.Errorf("decode initial_state: %w", err)
	}
	var shown []string
	for _, binding := range state.TerminalBindings {
		if string(binding.TerminalID) == id {
			return id, nil
		}
		if string(binding.SessionID) == id {
			shown = append(shown, string(binding.TerminalID))
		}
	}
	switch len(shown) {
	case 0:
		return "", fmt.Errorf("%s is neither a session nor a terminal of this daemon; list shows terminal_bindings", id)
	case 1:
		return shown[0], nil
	default:
		return "", fmt.Errorf("session %s shows in terminals %s; pass one of them as --id", id, strings.Join(shown, ", "))
	}
}

func attach(args []string) error {
	fs := flag.NewFlagSet("attach", flag.ExitOnError)
	id := fs.String("id", "", "session or terminal id (required)")
	cols := fs.Int("cols", 0, "requested columns (required)")
	rows := fs.Int("rows", 0, "requested rows (required)")
	text := fs.String("text", "", "text to type once attached")
	enter := fs.Bool("enter", false, "append carriage return")
	fs.Parse(args)
	if *id == "" || *cols <= 0 || *rows <= 0 {
		return errors.New("--id, --cols and --rows are required")
	}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	conn, _, err := websocket.Dial(ctx, wsURL(), nil)
	if err != nil {
		return fmt.Errorf("dial %s: %w", wsURL(), err)
	}
	conn.SetReadLimit(16 << 20)
	defer conn.Close(websocket.StatusNormalClosure, "")
	initial, err := hello(ctx, conn)
	if err != nil {
		return err
	}
	terminal, err := terminalOf(initial, *id)
	if err != nil {
		return err
	}
	commands := []map[string]any{
		{"cmd": protocol.CmdAttachSession, "id": terminal},
		{"cmd": protocol.CmdPtyResize, "id": terminal, "cols": *cols, "rows": *rows},
	}
	data := *text
	if *enter {
		data += "\r"
	}
	if data != "" {
		commands = append(commands, map[string]any{"cmd": protocol.CmdPtyInput, "id": terminal, "data": data, "source": "wsctl"})
	}
	for _, command := range commands {
		body, err := json.Marshal(command)
		if err != nil {
			return err
		}
		if err := conn.Write(ctx, websocket.MessageText, body); err != nil {
			return fmt.Errorf("write %s: %w", command["cmd"], err)
		}
	}
	fmt.Fprintf(os.Stderr, "attached to terminal %s at %dx%d; interrupt to detach\n", terminal, *cols, *rows)
	for {
		if _, _, err := conn.Read(ctx); err != nil {
			if ctx.Err() != nil {
				return nil
			}
			return fmt.Errorf("read: %w", err)
		}
	}
}

func list(_ []string) error {
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	conn, _, err := websocket.Dial(ctx, wsURL(), nil)
	if err != nil {
		return fmt.Errorf("dial %s: %w", wsURL(), err)
	}
	conn.SetReadLimit(16 << 20)
	defer conn.Close(websocket.StatusNormalClosure, "")

	data, err := hello(ctx, conn)
	if err != nil {
		return err
	}
	var event map[string]any
	if err := json.Unmarshal(data, &event); err != nil {
		return fmt.Errorf("decode: %w", err)
	}
	pretty, _ := json.MarshalIndent(map[string]any{
		"sessions":          event["sessions"],
		"terminal_bindings": event["terminal_bindings"],
		"desktops":          event["desktops"],
	}, "", "  ")
	fmt.Println(string(pretty))
	return nil
}

func seedContinuation(args []string) error {
	seed, err := seedFlag("seed-continuation", args)
	if err != nil {
		return err
	}
	requestID := newID("seed-doc")
	response, err := sendAndWaitMatch(fixed(map[string]any{"cmd": protocol.CmdSeedDocumentGet, "seed_id": seed, "request_id": requestID}),
		protocol.EventSeedDocumentGetResult, func(ev map[string]any) bool { return ev["request_id"] == requestID }, 10*time.Second)
	if err != nil {
		return err
	}
	if success, _ := response["success"].(bool); !success {
		message, _ := response["error"].(string)
		return fmt.Errorf("read %s: %s", seed, message)
	}
	document, _ := response["document"].(map[string]any)
	read, _ := document["seed"].(map[string]any)
	pretty, _ := json.MarshalIndent(map[string]any{
		"tender":       read["tender"],
		"continuation": read["continuation"],
	}, "", "  ")
	fmt.Println(string(pretty))
	return nil
}

func seedResume(args []string) error {
	seed, err := seedFlag("seed-resume", args)
	if err != nil {
		return err
	}
	requestID := newID("seed-resume")
	response, err := sendAndWaitMatch(fixed(map[string]any{"cmd": protocol.CmdSeedResume, "seed_id": seed, "request_id": requestID}),
		protocol.EventSeedResumeResult, func(ev map[string]any) bool { return ev["request_id"] == requestID }, 30*time.Second)
	if err != nil {
		return err
	}
	pretty, _ := json.MarshalIndent(response, "", "  ")
	fmt.Println(string(pretty))
	if success, _ := response["success"].(bool); !success {
		return errors.New("resume failed")
	}
	return nil
}

func seedFlag(name string, args []string) (string, error) {
	fs := flag.NewFlagSet(name, flag.ExitOnError)
	seed := fs.String("seed", "", "seed id (required)")
	fs.Parse(args)
	if *seed == "" {
		return "", errors.New("--seed is required")
	}
	return *seed, nil
}

func refreshPRs(args []string) error {
	if len(args) != 0 {
		return errors.New("refresh-prs takes no arguments")
	}
	response, err := sendAndWaitMatch(fixed(map[string]any{"cmd": "refresh_prs"}), "refresh_prs_result", func(map[string]any) bool { return true }, 60*time.Second)
	if err != nil {
		return err
	}
	if success, _ := response["success"].(bool); !success {
		message, _ := response["error"].(string)
		return fmt.Errorf("refresh PRs failed: %s", message)
	}
	fmt.Println("PR refresh completed")
	return nil
}

func request(args []string) error {
	fs := flag.NewFlagSet("request", flag.ExitOnError)
	raw := fs.String("json", "", "the command as JSON, with a request_id (required)")
	event := fs.String("event", "", "the reply event to wait for (required)")
	timeout := fs.Duration("timeout", 30*time.Second, "how long to wait for the reply")
	fs.Parse(args)
	var payload map[string]any
	if err := json.Unmarshal([]byte(*raw), &payload); err != nil {
		return fmt.Errorf("--json: %w", err)
	}
	id, _ := payload["request_id"].(string)
	if id == "" || *event == "" {
		return errors.New("--json needs a request_id, and --event is required")
	}
	response, err := sendAndWaitMatch(fixed(payload), *event, func(ev map[string]any) bool { return ev["request_id"] == id }, *timeout)
	if err != nil {
		return err
	}
	pretty, err := json.MarshalIndent(response, "", "  ")
	if err != nil {
		return err
	}
	fmt.Println(string(pretty))
	return nil
}

func sendCommand(args []string) error {
	fs := flag.NewFlagSet("send", flag.ExitOnError)
	raw := fs.String("json", "", "the command as JSON (required)")
	fs.Parse(args)
	var payload map[string]any
	if err := json.Unmarshal([]byte(*raw), &payload); err != nil {
		return fmt.Errorf("--json: %w", err)
	}
	return send(payload)
}

type command func(initial []byte) (map[string]any, error)

func fixed(payload map[string]any) command {
	return func([]byte) (map[string]any, error) { return payload, nil }
}

func send(payload map[string]any) error {
	return sendResolved(fixed(payload))
}

func sendResolved(build command) error {
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	conn, _, err := websocket.Dial(ctx, wsURL(), nil)
	if err != nil {
		return fmt.Errorf("dial %s: %w", wsURL(), err)
	}
	conn.SetReadLimit(16 << 20)
	defer conn.Close(websocket.StatusNormalClosure, "")

	initial, err := hello(ctx, conn)
	if err != nil {
		return err
	}
	payload, err := build(initial)
	if err != nil {
		return err
	}
	body, err := json.Marshal(payload)
	if err != nil {
		return err
	}
	if err := conn.Write(ctx, websocket.MessageText, body); err != nil {
		return fmt.Errorf("write: %w", err)
	}
	time.Sleep(150 * time.Millisecond)
	return nil
}

func sendAndWaitMatch(build command, expectedEvent string, match func(map[string]any) bool, timeout time.Duration) (map[string]any, error) {
	return sendAndWatch(build, expectedEvent, match, nil, timeout)
}

// sendAndWatch is sendAndWaitMatch that also hands every event before the reply to observe.
func sendAndWatch(build command, expectedEvent string, match func(map[string]any) bool, observe func(map[string]any), timeout time.Duration) (map[string]any, error) {
	ctx, cancel := context.WithTimeout(context.Background(), timeout+3*time.Second)
	defer cancel()
	conn, _, err := websocket.Dial(ctx, wsURL(), nil)
	if err != nil {
		return nil, fmt.Errorf("dial %s: %w", wsURL(), err)
	}
	conn.SetReadLimit(16 << 20)
	defer conn.Close(websocket.StatusNormalClosure, "")

	initial, err := hello(ctx, conn)
	if err != nil {
		return nil, err
	}
	payload, err := build(initial)
	if err != nil {
		return nil, err
	}
	body, err := json.Marshal(payload)
	if err != nil {
		return nil, err
	}
	if err := conn.Write(ctx, websocket.MessageText, body); err != nil {
		return nil, fmt.Errorf("write: %w", err)
	}

	deadline := time.Now().Add(timeout)
	for {
		remaining := time.Until(deadline)
		if remaining <= 0 {
			return nil, fmt.Errorf("timed out waiting for %s", expectedEvent)
		}
		readCtx, readCancel := context.WithTimeout(ctx, remaining)
		_, data, err := conn.Read(readCtx)
		readCancel()
		if err != nil {
			return nil, fmt.Errorf("read: %w", err)
		}
		var event map[string]any
		if err := json.Unmarshal(data, &event); err != nil {
			continue
		}
		if os.Getenv("WSCTL_TRACE") != "" {
			snippet := string(data)
			if len(snippet) > 300 {
				snippet = snippet[:300]
			}
			fmt.Fprintf(os.Stderr, "<- %s\n", snippet)
		}
		if observe != nil {
			observe(event)
		}
		if event["event"] == expectedEvent && match(event) {
			return event, nil
		}
	}
}

func hello(ctx context.Context, conn *websocket.Conn) ([]byte, error) {
	greeting := map[string]any{
		"cmd":          "client_hello",
		"client_kind":  "wsctl",
		"version":      "protocol-" + protocol.ProtocolVersion,
		"capabilities": []string{},
		"client_token": config.ClientToken(),
	}
	if clientProfile != "" {
		greeting["profile_id"] = clientProfile
	}
	body, err := json.Marshal(greeting)
	if err != nil {
		return nil, err
	}
	if err := conn.Write(ctx, websocket.MessageText, body); err != nil {
		return nil, fmt.Errorf("write client_hello: %w", err)
	}
	for {
		_, data, err := conn.Read(ctx)
		if err != nil {
			return nil, fmt.Errorf("read initial_state: %w", err)
		}
		var event struct {
			Event             string `json:"event"`
			SelectedProfileID string `json:"selected_profile_id"`
		}
		if err := json.Unmarshal(data, &event); err != nil {
			return nil, fmt.Errorf("decode: %w", err)
		}
		if event.Event == protocol.EventInitialState {
			if clientProfile != "" && event.SelectedProfileID != clientProfile {
				return nil, fmt.Errorf("the daemon has no profile with id %q", clientProfile)
			}
			return data, nil
		}
	}
}

func newID(prefix string) string {
	return fmt.Sprintf("%s-%d", prefix, time.Now().UnixNano())
}

func newUUID() string {
	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		return newID("sess")
	}
	b[6] = (b[6] & 0x0f) | 0x40
	b[8] = (b[8] & 0x3f) | 0x80
	return fmt.Sprintf("%x-%x-%x-%x-%x", b[0:4], b[4:6], b[6:8], b[8:10], b[10:16])
}

func liveDoc(args []string) error {
	fs := flag.NewFlagSet("live-doc", flag.ExitOnError)
	path := fs.String("path", "", "the document's path in the Notebook (required)")
	fs.Parse(args)
	if *path == "" {
		return errors.New("--path is required")
	}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	conn, _, err := websocket.Dial(ctx, wsURL(), nil)
	if err != nil {
		return fmt.Errorf("dial %s: %w", wsURL(), err)
	}
	conn.SetReadLimit(16 << 20)
	defer conn.Close(websocket.StatusNormalClosure, "")
	if _, err := hello(ctx, conn); err != nil {
		return err
	}
	body, err := json.Marshal(protocol.LiveDocOpenMessage{Cmd: protocol.CmdLiveDocOpen, Path: *path, RequestID: protocol.Ptr(newID("live-doc"))})
	if err != nil {
		return err
	}
	if err := conn.Write(ctx, websocket.MessageText, body); err != nil {
		return fmt.Errorf("write: %w", err)
	}
	opened := false
	for {
		_, data, err := conn.Read(ctx)
		if ctx.Err() != nil {
			return nil
		}
		if err != nil {
			return fmt.Errorf("read: %w", err)
		}
		var event struct {
			Event  string `json:"event"`
			Doc    string `json:"doc"`
			Client string `json:"client"`
		}
		if json.Unmarshal(data, &event) != nil || !strings.HasPrefix(event.Event, "live_doc_") {
			continue
		}
		fmt.Println(string(data))
		if event.Event == protocol.EventLiveDocSnapshot && !opened && event.Doc != "" {
			opened = true
			go sendAsLiveDocClient(ctx, conn, event.Doc, event.Client)
		}
	}
}

// sendAsLiveDocClient sends each stdin line as a command of the open's client.
func sendAsLiveDocClient(ctx context.Context, conn *websocket.Conn, doc, client string) {
	lines := bufio.NewScanner(os.Stdin)
	lines.Buffer(make([]byte, 1<<20), 16<<20)
	for lines.Scan() {
		command := map[string]any{}
		if err := json.Unmarshal(lines.Bytes(), &command); err != nil {
			fmt.Fprintf(os.Stderr, "command %q: %v\n", lines.Text(), err)
			continue
		}
		if _, ok := command["doc"]; !ok {
			command["doc"] = doc
		}
		if _, ok := command["client"]; !ok {
			command["client"] = client
		}
		body, err := json.Marshal(command)
		if err == nil {
			err = conn.Write(ctx, websocket.MessageText, body)
		}
		if err != nil {
			fmt.Fprintf(os.Stderr, "send %q: %v\n", lines.Text(), err)
		}
	}
}

func presenceReports() error {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	conn, _, err := websocket.Dial(ctx, wsURL(), nil)
	if err != nil {
		return fmt.Errorf("dial %s: %w", wsURL(), err)
	}
	conn.SetReadLimit(16 << 20)
	defer conn.Close(websocket.StatusNormalClosure, "")
	if _, err := hello(ctx, conn); err != nil {
		return err
	}
	go func() {
		for {
			if _, _, err := conn.Read(ctx); err != nil {
				return
			}
		}
	}()
	lines := bufio.NewScanner(os.Stdin)
	for lines.Scan() {
		line := strings.TrimSpace(lines.Text())
		if line == "" {
			continue
		}
		report := map[string]any{}
		if err := json.Unmarshal([]byte(line), &report); err != nil {
			return fmt.Errorf("report %q: %w", line, err)
		}
		report["cmd"] = protocol.CmdSetClientPresence
		body, err := json.Marshal(report)
		if err != nil {
			return err
		}
		if err := conn.Write(ctx, websocket.MessageText, body); err != nil {
			return fmt.Errorf("write: %w", err)
		}
		fmt.Printf("%s sent %s\n", time.Now().UTC().Format(time.RFC3339Nano), body)
	}
	return lines.Err()
}
