package daemon_test

import (
	"encoding/json"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const cardsManifest = `name  = "notes"
title = "Notes"

[screen.pinned]
script = "pinned.luau"
place  = "chat"

[screen.board]
script = "board.luau"
place  = "tile"
`

const cardsScript = "local ui = require(\"@rune/ui\")\n\nreturn {\n\trender = function()\n\t\treturn ui.text(\"pinned\")\n\tend,\n}\n"

// cardsChat is an idle chat whose profile has the module notes.
func cardsChat(t *testing.T, w *world, h fakeagent.Harness) (*testworld.Peer, *client.Client, string) {
	t.Helper()
	app, cli := w.App(), w.Client()
	setSetting(t, app, "modules_enabled", "true")
	session := acpChat(t, w, app, h, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	notesModule(t, cli, session)
	return app, cli, session
}

// notesModule gives the session's profile the module notes, with the chat screen pinned and the tile screen board, in a
// folder the home has not taken yet, as one copied in by hand.
func notesModule(t *testing.T, cli *client.Client, session string) {
	t.Helper()
	var made protocol.ModuleResult
	if err := cli.RunCommand("module new", protocol.SessionID(session), command.ModuleNewArgs{Module: "notes"}, &made); err != nil {
		t.Fatalf("module new: %v", err)
	}
	folder := protocol.Deref(made.Module.Folder)
	var removed protocol.ModuleRemoveResult
	if err := cli.RunCommand("module remove", protocol.SessionID(session), command.ModuleRemoveArgs{Module: "notes"}, &removed); err != nil {
		t.Fatalf("module remove: %v", err)
	}
	writeModuleFiles(t, folder, map[string]string{"module.toml": cardsManifest, "pinned.luau": cardsScript, "board.luau": cardsScript})
}

func placeCard(cli *client.Client, session, card, subject, text string) (protocol.ChatPlaceResult, error) {
	var placed protocol.ChatPlaceResult
	err := cli.RunCommand("chat place", protocol.SessionID(session), command.ChatPlaceArgs{Card: card, Subject: json.RawMessage(subject), Text: text}, &placed)
	return placed, err
}

func chatStatus(screen *chatScreen) any {
	state, _ := screen.held["state"].(map[string]any)
	return state["status"]
}

func cardTexts(rows []chatRow) []string {
	var texts []string
	for _, r := range rows {
		text := r.Text
		if r.Tag == "assistant" && strings.HasPrefix(text, "card/") {
			text = "card/…"
		}
		texts = append(texts, r.Tag+": "+text)
	}
	return texts
}

func TestModulesCardPlacedOutsideARunLeavesTheChatIdleAndOneInARunComesAfterItsAnswerThroughARestart(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t, fakeagent.Codex)
	app, cli, session := cardsChat(t, w, fakeagent.Codex)
	screen := watchChat(t, app, session, "screen-1", nil)

	if _, err := placeCard(cli, session, "notes/pinned", "", "Pinned outside a run"); err != nil {
		t.Fatalf("a card placed with no run open: %v", err)
	}
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "card" && r.Text == "Pinned outside a run" })
	if status := chatStatus(screen); status != "idle" {
		t.Fatalf("with only a card after the last run the chat stands %v, want idle", status)
	}

	sending := sendToChat(t, app, session, "words-1", "run attn chat place notes/pinned --text 'Pinned in the run'")
	want := []string{"card: Pinned outside a run", "user: run attn chat place notes/pinned --text 'Pinned in the run'", "assistant: card/…", "card: Pinned in the run"}
	if got := cardTexts(turnRows(t, app, session, sending)); !slices.Equal(got, want) {
		t.Fatalf("the chat's rows are %q, want %q: the card placed in the run after the run's answer", got, want)
	}

	w.restart()
	app = w.App()
	testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if got := cardTexts(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows); !slices.Equal(got, want) {
		t.Fatalf("after a restart the chat's rows are %q, want %q", got, want)
	}
	after := watchChat(t, app, session, "screen-2", nil)
	after.awaitRow(func(r chatRow) bool { return r.Tag == "card" && r.Text == "Pinned in the run" })
	if got := cardTexts(after.rows); !slices.Equal(got, want) {
		t.Fatalf("after a restart the chat's timeline is %q, want %q", got, want)
	}
	if status := chatStatus(after); status != "idle" {
		t.Fatalf("after a restart the chat stands %v, want idle", status)
	}
	read, err := w.Client().SessionTranscript(session, "")
	if err != nil {
		t.Fatalf("read the chat's transcript: %v", err)
	}
	cards := slices.DeleteFunc(transcriptTexts(read.Events), func(e string) bool { return !strings.HasPrefix(e, "card: ") })
	if !slices.Equal(cards, []string{"card: Pinned in the run", "card: Pinned outside a run"}) {
		t.Fatalf("the chat's transcript tells its cards as %q, want each card's text, newest first", cards)
	}
}

func TestModulesCardIsPlacedByAnAgentInItsOwnChatByCommandAndByToolAndAnythingElseIsRefused(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t, fakeagent.Codex, fakeagent.Claude)
	app, cli, session := cardsChat(t, w, fakeagent.Codex)
	var planted protocol.SeedPlantResult
	if err := cli.RunCommand("seed plant", protocol.SessionID(session), command.SeedPlantArgs{Title: "Clean up the flaky tests"}, &planted); err != nil {
		t.Fatalf("seed plant: %v", err)
	}

	sending := sendToChat(t, app, session, "words-1", "record return chat_place({card: \"notes/pinned\", subject: {seed: \""+planted.ID+"\"}, text: \"Pinned by the tool\"})")
	rows := turnRows(t, app, session, sending)
	card := rows[len(rows)-1]
	if card.Tag != "card" || card.Module != "notes" || card.Screen != "pinned" || card.Text != "Pinned by the tool" || string(card.CardSubject) != `{"seed":"`+planted.ID+`"}` {
		t.Fatalf("the tool placed %+v (subject %s), want notes/pinned for the seed, after the run's answer", card, card.CardSubject)
	}

	for _, c := range []struct{ card, subject, refusal string }{
		{"notes/board", "", "has place tile, and a card needs a screen with place chat"},
		{"notes/gone", "", "the module notes has no screen gone"},
		{"ledger/pinned", "", "ledger"},
		{"notes/pinned", `{"seed":"s-zzzzzz"}`, "your profile has no seed s-zzzzzz"},
		{"notes/pinned", `{"ask":"a-zzzzzz"}`, "your profile has no ask a-zzzzzz"},
		{"notes/pinned", `{"bot":"b-1"}`, "your profile has no bot b-1"},
		{"notes/pinned", `{"seed":3}`, "the id of a seed"},
	} {
		if _, err := placeCard(cli, session, c.card, c.subject, "Refused"); err == nil || !strings.Contains(err.Error(), c.refusal) {
			t.Errorf("chat place %s %s answered %v, want a refusal saying %q", c.card, c.subject, err, c.refusal)
		}
	}

	setSetting(t, app, "bots_enabled", "true")
	ledger := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	if _, err := placeCard(cli, session, "notes/pinned", `{"bot":"`+ledger.ID+`"}`, "Pinned for Ledger"); err != nil {
		t.Errorf("chat place for the profile's bot %s: %v", ledger.ID, err)
	}

	other := acpChat(t, w, app, fakeagent.Codex, "")
	testworld.AwaitSession(app, other, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	sending = sendToChat(t, app, session, "words-2", "run attn chat place --session "+other+" notes/pinned --text 'Into another chat'")
	if answer := turnRows(t, app, session, sending); !strings.Contains(answer[len(answer)-1].Text, "flag provided but not defined: -session") {
		t.Fatalf("placing into another chat answered %q, want a refusal of --session", answer[len(answer)-1].Text)
	}
	sending = sendToChat(t, app, session, "words-3", "record return chat_place({session: \""+other+"\", card: \"notes/pinned\", text: \"Into another chat\"})")
	if answer := turnRows(t, app, session, sending); !strings.Contains(answer[len(answer)-1].Text, "session") {
		t.Fatalf("placing into another chat by tool answered %q, want a refusal of session", answer[len(answer)-1].Text)
	}
	for _, r := range readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(other)}).Rows {
		if r.Tag == "card" {
			t.Fatalf("another chat holds the card %+v", r)
		}
	}
	if _, err := placeCard(cli, "s1-not-a-chat", "notes/pinned", "", "Nowhere"); err == nil {
		t.Fatal("chat place from a session that is no chat was not refused")
	}
	var guide string
	if err := cli.RunCommand("module guide", protocol.SessionID(session), command.ModuleGuideArgs{}, &guide); err != nil {
		t.Fatalf("module guide: %v", err)
	}
	if !strings.Contains(guide, "attn chat place") {
		t.Error("the module guide does not teach attn chat place")
	}
	for _, key := range []string{"chat_agents_enabled", "modules_enabled"} {
		setSetting(t, app, key, "false")
		if _, err := placeCard(cli, session, "notes/pinned", "", "Off"); err == nil || !strings.Contains(err.Error(), key) {
			t.Errorf("chat place with %s off answered %v, want a refusal naming the setting", key, err)
		}
	}
}

func TestModulesCardReadsAsItsTextToAHarnessTheChatSwitchesTo(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t, fakeagent.Codex, fakeagent.Claude)
	app, cli, session := cardsChat(t, w, fakeagent.Codex)
	if _, err := placeCard(cli, session, "notes/pinned", "", "Pinned before the switch"); err != nil {
		t.Fatalf("chat place: %v", err)
	}

	switchTo(t, app, session, "model-1", fakeagent.Claude, "claude-sonnet-fake")
	sendToChat(t, app, session, "words-1", "and now?")
	told := w.HeadlessTask()
	requireTold(t, "Claude", told.Prompt, []string{"<card screen=\"notes/pinned\">\nPinned before the switch\n</card>"}, nil, "and now?")
	told.Answer("noted")
}

func TestModulesCardPlacedAfterAClaudeChatsLastRunLeavesItCompactingWhileIdleAndBeforeTheNextMessage(t *testing.T) {
	requireModuleChecker(t)
	for _, tc := range []struct {
		mode string
		line string
	}{
		{"before_cache_expires", "Compacted while idle · 300k → 20k tokens"},
		{"on_return", "Compacted before your message · 300k → 20k tokens"},
	} {
		t.Run(tc.mode, func(t *testing.T) {
			w := newWorld(t, fakeagent.Claude)
			app, cli := w.App(), w.Client()
			for key, value := range map[string]string{"modules_enabled": "true", "chat_idle_compaction_enabled": "true", "chat_idle_compaction": tc.mode} {
				setSetting(t, app, key, value)
			}
			session := claudeChatFake().idle(t, w, app)
			notesModule(t, cli, session)
			mark := sendToChat(t, app, session, "words-1", "fill context")
			w.HeadlessTask().AnswerWithCache("filled", 300_000, 5*time.Minute)
			turnEnded(app, session, mark)
			if _, err := placeCard(cli, session, "notes/pinned", "", "Pinned after the run"); err != nil {
				t.Fatalf("chat place: %v", err)
			}

			if tc.mode == "before_cache_expires" {
				w.awaitArmed(harness.ChatCompactTimer)
				w.advance(3 * time.Minute)
			} else {
				w.advance(6 * time.Minute)
				mark = sendToChat(t, app, session, "words-2", "follow up")
			}
			compact := w.HeadlessTask()
			if compact.Prompt != "/compact" {
				t.Fatalf("with a card after its last run the chat sent %q, want /compact first", compact.Prompt)
			}
			compact.StartCompacting()
			w.HeadlessTask().Compacted(300_000, 20_000)
			w.HeadlessTask().Answer("")
			if tc.mode == "on_return" {
				w.HeadlessTask().Answer("answered")
				turnEnded(app, session, mark)
			}
			screen := watchChat(t, app, session, "screen-1", nil)
			screen.awaitRow(func(r chatRow) bool { return r.Tag == "notice" && r.Text == tc.line })
		})
	}
}
