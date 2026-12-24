package claude

import (
	"context"
	"errors"
	"fmt"
	"io"
	"math/rand/v2"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/rustvalues"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

// rustModStep is one step of what a mod, a session and the clock do, with what Go answered. tests/claude_mod.rs takes the
// same steps against the Rust adapter.
type rustModStep struct {
	Do string `json:"do"`
	// As names what a later step waits for: a poll, or input on its way.
	As    string        `json:"as,omitempty"`
	At    string        `json:"at,omitempty"`
	Body  string        `json:"body,omitempty"`
	Input *rustModInput `json:"input,omitempty"`
	// Arms is the timer that is armed once the step has taken effect.
	Arms   string   `json:"arms,omitempty"`
	Answer string   `json:"answer"`
	Said   []string `json:"said"`
}

type rustModInput struct {
	Text            string          `json:"text"`
	User            bool            `json:"user"`
	Turn            harness.TurnUse `json:"turn"`
	Ring            string          `json:"ring"`
	PendingApproval bool            `json:"pending_approval"`
	AskedInTurn     bool            `json:"asked_in_turn"`
}

type rustModWorld struct {
	t       *testing.T
	h       *rustHost
	adapter claudeHarness
	client  *http.Client
	polls   map[string]chan string
	hangups map[string]func()
	taking  map[string]chan harness.Custody
	steps   []rustModStep
}

func TestTheRustDaemonsClaudeModAnswersAsGos(t *testing.T) {
	h := newRustHost(t)
	rustStandIn(t, h, nil)
	rustWrite(t, filepath.Join(filepath.Dir(h.executable), "version"), "2.1.360 (Claude Code)\n", 0o600)
	w := &rustModWorld{
		t: t, h: h, adapter: newClaudeHarness(h), polls: map[string]chan string{}, hangups: map[string]func(){}, taking: map[string]chan harness.Custody{},
		client: &http.Client{Transport: &http.Transport{DisableKeepAlives: true, DialContext: func(context.Context, string, string) (net.Conn, error) {
			return net.Dial("unix", claudemod.SocketPath(h.DataDir()))
		}}},
	}
	if err := w.adapter.Start(t.Context()); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(w.adapter.Stop)
	w.live()
	rustvalues.Matches(t, "claude_mod.json", w.steps)
}

func (w *rustModWorld) request(ctx context.Context, method, path, body string) string {
	req, err := http.NewRequestWithContext(ctx, method, "http://attn"+path, strings.NewReader(body))
	if err != nil {
		w.t.Fatal(err)
	}
	res, err := w.client.Do(req)
	if err != nil {
		return "hung up"
	}
	defer func() { _ = res.Body.Close() }()
	answer, _ := io.ReadAll(res.Body)
	return fmt.Sprintf("%d %s", res.StatusCode, answer)
}

func (w *rustModWorld) take(step rustModStep) string {
	w.t.Helper()
	armings := w.h.clock.Armings()
	switch step.Do {
	case "poll":
		ctx, cancel := context.WithCancel(w.t.Context())
		answered := make(chan string, 1)
		w.polls[step.As], w.hangups[step.As] = answered, cancel
		go func() { answered <- w.request(ctx, http.MethodGet, claudeModPollPath+"?"+step.At, "") }()
	case "reply":
		step.Answer = <-w.polls[step.As]
	case "hangup":
		w.hangups[step.As]()
		<-w.polls[step.As]
	case "send":
		method, path, _ := strings.Cut(step.At, " ")
		step.Answer = w.request(w.t.Context(), method, path, step.Body)
		if strings.HasPrefix(step.Answer, "400") && step.As == "damaged" {
			step.Answer = "400"
		}
	case "deliver", "compact":
		in := harness.Input{ID: step.As, Text: step.Input.Text, Turn: step.Input.Turn, PendingApproval: step.Input.PendingApproval, AskedInTurn: step.Input.AskedInTurn}
		if step.Input.User {
			in.Voice = harness.VoiceUser
		}
		if step.Input.Ring != "" {
			in.Ring = &protocol.InboxRingRecord{Address: step.Input.Ring, AuthorizedSeeds: []string{"s-<1>"}}
		}
		conversation := w.adapter.Conversation(harness.SessionFacts{Session: harness.SessionID("session-of-" + step.At), Harness: claudeID, Kind: harness.Terminal, Terminal: harness.TerminalID(step.At)})
		answered := make(chan harness.Custody, 1)
		w.taking[step.As] = answered
		go func() {
			if step.Do == "compact" {
				answered <- conversation.Compact(w.t.Context(), in)
				return
			}
			answered <- conversation.Deliver(w.t.Context(), in)
		}()
	case "custody":
		custody := <-w.taking[step.As]
		step.Answer = fmt.Sprintf("%d|%t|%s", custody.Outcome, custody.At.IsZero(), custody.Reason)
	case "advance":
		by, err := time.ParseDuration(step.At)
		if err != nil {
			w.t.Fatal(err)
		}
		w.h.clock.Advance(by)
	case "reported":
		w.h.mu.Lock()
		reported := w.h.reported[step.As]
		w.h.mu.Unlock()
		reported()
	case "reach":
		reach := w.adapter.Reach(w.t.Context(), harness.SessionFacts{Terminal: harness.TerminalID(step.At)})
		step.Answer = fmt.Sprintf("%t|%s", reach.Up, reach.Reason)
	case "can_compact":
		err := w.adapter.Conversation(harness.SessionFacts{Session: harness.SessionID("session-of-" + step.At)}).CanCompact()
		step.Answer = rustError(err)
	case "launch":
		_, err := w.adapter.Launch(w.t.Context(), harness.LaunchRequest{Terminal: harness.TerminalID(step.At), Dir: "/work"})
		step.Answer = w.h.shown(rustError(err))
	case "recover":
		w.adapter.Recover(w.t.Context(), harness.RecoverMonitors)
	case "stop":
		w.adapter.Stop()
		if _, err := os.Stat(claudemod.SocketDir(w.h.DataDir())); !errors.Is(err, os.ErrNotExist) {
			w.t.Fatalf("the socket's folder is left: %v", err)
		}
	default:
		w.t.Fatalf("no step %q", step.Do)
	}
	if step.Arms != "" && !w.h.clock.AwaitArmedSince(w.t.Context(), stepclock.Name(step.Arms), armings) {
		w.t.Fatalf("%s was not armed by %+v", step.Arms, step)
	}
	w.h.clock.AwaitIdle(w.t.Context())
	w.h.life.running.Wait()
	step.Said = w.h.taken()
	w.steps = append(w.steps, step)
	return step.Answer
}

const (
	rustHold  = string(claudemod.PollHoldTimer)
	rustReach = string(claudemod.ReachTimer)
	rustAck   = string(claudemod.AckTimer)
	rustGrace = string(claudemod.GraceTimer)
)

func (w *rustModWorld) poll(as, terminal, instance string, more ...string) {
	w.take(rustModStep{Do: "poll", As: as, At: "terminal=" + terminal + "&instance=" + instance + strings.Join(more, ""), Arms: rustHold})
}

func (w *rustModWorld) reply(as string) string { return w.take(rustModStep{Do: "reply", As: as}) }

func (w *rustModWorld) post(path, body string) string {
	return w.take(rustModStep{Do: "send", At: "POST " + path, Body: body})
}

func (w *rustModWorld) ack(terminal, instance, id, outcome string, more ...string) {
	w.post(claudeModAckPath, fmt.Sprintf(`{"terminal":"%s","instance":"%s","id":"%s","outcome":"%s"%s}`, terminal, instance, id, outcome, strings.Join(more, "")))
}

func (w *rustModWorld) deliver(id, terminal string, in rustModInput) {
	w.take(rustModStep{Do: "deliver", As: id, At: terminal, Input: &in, Arms: rustAck})
}

func (w *rustModWorld) custody(id string) { w.take(rustModStep{Do: "custody", As: id}) }

func (w *rustModWorld) advance(by string) { w.take(rustModStep{Do: "advance", At: by}) }

// handed is input that a waiting mod took from its poll and has not answered for.
func (w *rustModWorld) handed(id, terminal, instance string, in rustModInput) {
	w.poll("poll-"+id, terminal, instance)
	w.deliver(id, terminal, in)
	w.reply("poll-" + id)
}

func (w *rustModWorld) held(id, terminal, instance string, in rustModInput) {
	w.handed(id, terminal, instance, in)
	w.ack(terminal, instance, id, "held")
	w.custody(id)
}

func (w *rustModWorld) live() {
	refused := func(id, terminal string, in rustModInput) {
		w.take(rustModStep{Do: "deliver", As: id, At: terminal, Input: &in})
		w.custody(id)
	}
	compact := func(id, terminal string) {
		w.take(rustModStep{Do: "compact", As: id, At: terminal, Input: &rustModInput{}})
	}
	w.take(rustModStep{Do: "reach", At: "t1"})
	refused("early", "t1", rustModInput{Text: "hi"})
	compact("early-compact", "t1")
	w.custody("early-compact")

	w.poll("first", "t1", "a")
	w.take(rustModStep{Do: "reach", At: "t1"})
	w.take(rustModStep{Do: "can_compact", At: "t1"})
	w.take(rustModStep{Do: "can_compact", At: "t2"})
	w.deliver("mail", "t1", rustModInput{Text: "mail <b> \"é\""})
	w.reply("first")
	w.ack("t1", "a", "mail", "held")
	w.custody("mail")
	w.ack("t1", "a", "mail", "submitted")

	w.handed("words", "t1", "a", rustModInput{Text: "stop", User: true, Turn: harness.Interrupt, Ring: "s-1"})
	w.ack("t1", "b", "words", "interrupted")
	w.ack("t1", "a", "words", "interrupted")
	w.custody("words")
	w.handed("refused", "t1", "a", rustModInput{Turn: harness.Steer})
	w.ack("t1", "a", "refused", "refused", `,"reason":"too long"`)
	w.custody("refused")
	w.handed("typed", "t1", "a", rustModInput{})
	w.ack("t1", "a", "typed", "for_typing", `,"reason":"a slash command"`)
	w.custody("typed")
	w.handed("stopped", "t1", "a", rustModInput{})
	w.ack("t1", "a", "stopped", "stopped", `,"stopped_turn":"x","stopped_ms_ago":1000`)
	w.custody("stopped")
	w.handed("stopped-again", "t1", "a", rustModInput{})
	w.ack("t1", "a", "stopped-again", "stopped", `,"stopped_turn":"x","stopped_ms_ago":900000`)
	w.custody("stopped-again")
	w.handed("stopped-long-ago", "t1", "a", rustModInput{})
	w.ack("t1", "a", "stopped-long-ago", "stopped", `,"stopped_turn":"y","stopped_ms_ago":300000`)
	w.custody("stopped-long-ago")
	w.ack("t1", "a", "mail", "exploded")
	w.ack("t1", "a", "nobody", "appended", `,"ring":{"address":"s-2"}`)
	w.ack("nowhere", "a", "nobody", "submitted", `,"ring":{"address":"s-3"}`)
	refused("as-the-user", "t1", rustModInput{Turn: harness.Steer, User: true})
	refused("beside-an-approval", "t1", rustModInput{PendingApproval: true})
	refused("over-a-question", "t1", rustModInput{PendingApproval: true, AskedInTurn: true, Turn: harness.Interrupt})
	w.poll("question", "t1", "a")
	w.deliver("to-a-question", "t1", rustModInput{PendingApproval: true, AskedInTurn: true, Turn: harness.Steer})
	w.reply("question")
	w.ack("t1", "a", "to-a-question", "appended")
	w.ack("t1", "a", "to-a-question", "submitted")

	w.poll("replaced", "t1", "a")
	w.poll("replacing", "t1", "a")
	w.reply("replaced")
	w.take(rustModStep{Do: "hangup", As: "replacing", Arms: rustReach})
	w.deliver("queued-1", "t1", rustModInput{Text: "1"})
	w.deliver("queued-2", "t1", rustModInput{Text: "2"})
	for _, id := range []string{"queued-1", "queued-2"} {
		w.take(rustModStep{Do: "poll", As: "poll-" + id, At: "terminal=t1&instance=a"})
		w.reply("poll-" + id)
		w.ack("t1", "a", id, "submitted")
	}
	w.custody("queued-1")
	w.custody("queued-2")

	w.poll("held-open", "t1", "a")
	w.advance("25s")
	w.reply("held-open")
	w.deliver("too-late", "t1", rustModInput{})
	w.advance("5s")
	w.custody("too-late")
	w.take(rustModStep{Do: "reach", At: "t1"})

	w.handed("unanswered", "t1", "a", rustModInput{})
	w.advance("5s")
	w.poll("still-here", "t1", "a")
	w.advance("5s")
	w.custody("unanswered")

	turn := func(turn string, running bool) {
		w.post(claudeModTurnPath, fmt.Sprintf(`{"terminal":"t1","instance":"a","turn":"%s","running":%t}`, turn, running))
	}
	turn("", true)
	w.take(rustModStep{Do: "send", At: "POST " + claudeModTurnPath, Body: `{"terminal":"t1","instance":"a","turn":"long","running":true}`, Arms: rustGrace})
	turn("other", false)
	for round := range 14 {
		w.advance("20s")
		w.poll(fmt.Sprint("round-", round), "t1", "a", "&turn=long")
	}
	w.advance("20s")
	w.reply("round-13")
	w.poll("after-grace", "t1", "a", "&turn=long")
	w.advance("4s")
	turn("long", false)
	w.poll("before-the-reload", "t1", "a")

	w.held("held-mail", "t1", "a", rustModInput{Text: "mail"})
	w.held("held-ring", "t1", "a", rustModInput{Text: "ring", Ring: "s-4"})
	w.held("held-words", "t1", "a", rustModInput{Text: "words", User: true})
	w.held("held-steer", "t1", "a", rustModInput{Text: "steer", Turn: harness.Steer, User: false})
	returned := func(terminal, instance, returns string) {
		w.post(claudeModReturnPath, fmt.Sprintf(`{"terminal":"%s","instance":"%s","returns":[%s]}`, terminal, instance, returns))
	}
	ring := `{"id":"held-ring","ring":{"address":"s-4"}},{"id":"far-ring","ring":{"address":"s-5"}}`
	returned("t1", "a", ring)
	returned("t1", "a", ring)
	w.take(rustModStep{Do: "reported", As: "held-ring"})
	returned("t1", "a", ring)
	w.take(rustModStep{Do: "reported", As: "far-ring"})
	returned("t1", "a", ring)
	returned("t1", "a", `{"id":"held-words","turn":"steer"},{"id":"held-mail"},{"id":"far-words","text":"far","user_words":true,"turn":"steer"},{"id":"far-mail","text":"far"}`)
	returned("t1", "other", `{"id":"held-steer"}`)
	returned("hidden", "h", `{"id":"hidden-words","text":"far","user_words":true},{"id":"hidden-mail"}`)
	returned("hidden", "h", "")

	w.held("again-1", "t1", "a", rustModInput{Text: "one", User: true})
	w.held("again-2", "t1", "a", rustModInput{Text: "two", User: true, Ring: "s-6"})
	for _, outcome := range []string{"compacted", "skipped", "failed", "busy", "exploded", "ready"} {
		id := "compact-" + outcome
		w.poll("poll-"+id, "t1", "a")
		compact(id, "t1")
		w.reply("poll-" + id)
		w.custody(id)
		w.post(claudeModCompactedPath, fmt.Sprintf(`{"terminal":"t1","instance":"a","id":"%s","outcome":"%s","reason":"why"}`, id, outcome))
	}
	w.post(claudeModCompactedPath, `{"terminal":"t1","instance":"b","id":"compact-ready","outcome":"compacted"}`)
	w.post(claudeModCompactedPath, `{"terminal":"t1","instance":"a","id":"compact-ready","outcome":"busy"}`)
	w.handed("lost", "t1", "a", rustModInput{})
	w.poll("reloaded", "t1", "b")
	w.custody("lost")
	w.take(rustModStep{Do: "poll", As: "outdated", At: "terminal=t1&instance=a"})
	w.reply("outdated")
	w.held("before-the-end", "t1", "b", rustModInput{Text: "end", User: true})
	w.advance("5s")

	for _, end := range []string{
		`"hook_event_name":"Stop","background_tasks":[{"id":"wv9p74ip7","type":"workflow","status":"running","name":"hello-parallel"}],"session_crons":[]`,
		`"background_tasks":[{"type":"workflow","status":"completed"},{"type":"shell","status":" Running "},{"status":"running"},{"status":5},null,{"type":7,"status":"running","id":" "}]`,
		`"transcript_path":"/t.jsonl","session_crons":[{"id":"43f0809f"},{"id":"2b1dec68"},null]`,
		`"background_tasks":[{"id":"b","type":"shell","status":"running","description":"Sleep","command":"sleep 90"},{"id":"a","type":"subagent","status":"running","description":"Run","agent_type":"general-purpose"},{"id":"m1","type":"monitor","status":"running","server":"ci","tool":"watch"}]`,
		`"background_tasks":null,"session_crons":null`,
	} {
		w.post(claudeModStopPath, `{"terminal":"t1",`+end+"}")
	}
	w.post(claudeModStopPath, "{}")

	for _, at := range []string{"GET /", "GET /claude/ack", "POST /claude/next", "DELETE /claude/ack", "GET /claude/next", "GET /claude/next?terminal=t1", "GET /claude/next?instance=a&terminal=", "POST /claude/ack/"} {
		w.take(rustModStep{Do: "send", At: at})
	}

	w.take(rustModStep{Do: "launch", At: "t3"})
	w.poll("polled-in-time", "t3", "a")
	w.take(rustModStep{Do: "launch", At: "t5"})
	w.take(rustModStep{Do: "launch", At: "t3"})
	w.advance("30s")
	w.reply("polled-in-time")

	w.take(rustModStep{Do: "recover", Arms: rustReach})
	w.take(rustModStep{Do: "reach", At: "t4"})
	w.take(rustModStep{Do: "reach", At: "unwatched"})
	w.advance("5s")

	w.damage()

	w.poll("open", "t1", "z")
	w.take(rustModStep{Do: "stop"})
	w.reply("open")
	w.take(rustModStep{Do: "launch", At: "t3"})
}

// damage sends messages that were damaged on their way.
func (w *rustModWorld) damage() {
	w.poll("beside-the-damage", "t9", "a")
	random := rand.New(rand.NewPCG(7, 8))
	for _, message := range [][2]string{
		{claudeModAckPath, `{"terminal":"t9","instance":"a","id":"x","outcome":"held","ring":{"address":"s-1","captures":["c"]},"stopped_turn":"t","stopped_ms_ago":12}`},
		{claudeModReturnPath, `{"terminal":"t9","instance":"a","returns":[{"id":"x","text":"t","user_words":true,"turn":"steer"},{"id":"y"}]}`},
		{claudeModCompactedPath, `{"terminal":"t9","instance":"a","id":"x","outcome":"failed","reason":"r"}`},
		{claudeModStopPath, `{"terminal":"t9","transcript_path":"/x","background_tasks":[{"id":"x","status":"running"}],"session_crons":[{}]}`},
		{claudeModTurnPath, `{"terminal":"t9","instance":"a","turn":"t","running":false}`},
	} {
		for range 40 {
			w.take(rustModStep{Do: "send", As: "damaged", At: "POST " + message[0], Body: damaged(random, message[1], `{}[]",:\0n1 -.et`)})
		}
	}
}
