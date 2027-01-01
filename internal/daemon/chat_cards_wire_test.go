package daemon_test

import (
	"encoding/json"
	"path/filepath"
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
	session := acpChat(t, w, app, h, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	notesModule(t, cli, session)
	return app, cli, session
}

// notesModule gives the session's profile the module notes, with the chat screen pinned and the tile screen board.
func notesModule(t *testing.T, cli *client.Client, session string) {
	t.Helper()
	folder := filepath.Join(t.TempDir(), "notes")
	writeModuleFiles(t, folder, map[string]string{"module.toml": cardsManifest, "pinned.luau": cardsScript, "board.luau": cardsScript})
	var installed protocol.ModuleInstallResult
	if err := cli.RunCommand("module install", protocol.SessionID(session), command.ModuleInstallArgs{Source: folder}, &installed); err != nil {
		t.Fatalf("module install: %v", err)
	}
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

func TestModulesCardPlacedAfterAClaudeChatsLastRunLeavesItCompactingWhileIdle(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	session := claudeChatFake().idle(t, w, app)
	notesModule(t, cli, session)
	mark := sendToChat(t, app, session, "words-1", "fill context")
	w.HeadlessTask().AnswerWithCache("filled", 300_000, 5*time.Minute)
	turnEnded(app, session, mark)
	if _, err := placeCard(cli, session, "notes/pinned", "", "Pinned after the run"); err != nil {
		t.Fatalf("chat place: %v", err)
	}

	w.awaitArmed(harness.ChatCompactTimer)
	w.advance(3 * time.Minute)
	compact := w.HeadlessTask()
	if compact.Prompt != "/compact" {
		t.Fatalf("with a card after its last run the quiet chat sent %q, want /compact", compact.Prompt)
	}
	compact.StartCompacting()
	w.HeadlessTask().Compacted(300_000, 20_000)
	w.HeadlessTask().Answer("")
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "notice" && r.Text == "Compacted while idle · 300k → 20k tokens"
	})
}
