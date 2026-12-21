package daemon_test

import (
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

const switcherView = `# Two key flows

:::question flow
Which flow felt right?
- [ ] Flow A
- [ ] Flow B
:::
`

func showAsksView(w *world, app *testworld.Peer, desktop, tile, path string) {
	app.T.Helper()
	app.Send(protocol.AsksViewShowMessage{Cmd: protocol.CmdAsksViewShow, DesktopID: protocol.Ptr(desktop), TileID: protocol.Ptr(tile), Path: protocol.Ptr(path)})
	w.settle()
}

func referenceKinds(references []protocol.AskReference) map[string]protocol.AskReferenceKind {
	kinds := map[string]protocol.AskReferenceKind{}
	for _, reference := range references {
		kinds[reference.Text] = reference.Kind
	}
	return kinds
}

func TestAnAskThatLinksAViewTagsItAndTheAsksPanelGetsItAsATileGetsItsView(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "asks_enabled", "true")
		setSetting(t, app, "surfaces_enabled", "true")
		setSetting(t, app, "artifacts_enabled", "false")
		folder := w.Path("docs")
		view := filepath.Join(folder, "switcher.md")
		writeViewFolder(t, folder, map[string]string{"switcher.md": switcherView, "plan.md": "# The plan\n"})
		markdown := "Try both: [the switcher](switcher.md), and read [the plan](plan.md).\n\n" + cacheAsk

		before, err := cli.AskOpen("s1", "", markdown, "", folder)
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		if kinds := referenceKinds(before.References); kinds["switcher.md"] != protocol.AskReferenceKindFile {
			t.Fatalf("with artifacts_enabled off the ask's links are %v, want the view a plain file", kinds)
		}
		setSetting(t, app, "artifacts_enabled", "true")
		asked, err := cli.AskOpen("s1", "", markdown, "", folder)
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		if got, want := referenceKinds(asked.References), map[string]protocol.AskReferenceKind{"switcher.md": protocol.AskReferenceKindView, "plan.md": protocol.AskReferenceKindFile}; len(got) != 2 || got["switcher.md"] != want["switcher.md"] || got["plan.md"] != want["plan.md"] {
			t.Fatalf("the ask's links are %v, want %v", got, want)
		}

		place := viewTileOf{desktop: "asks", tile: asked.ID + "-switcher"}
		showAsksView(w, app, place.desktop, place.tile, view)
		shown := testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.DesktopID == place.desktop && m.TileID == place.tile && m.View != nil
		})
		if shown.Path != view || shown.Answers == nil {
			t.Fatalf("the panel's place got %s with answers %v, want the view with its answers", shown.Path, shown.Answers)
		}

		answerView(t, app, place, protocol.ViewAnswer{Part: protocol.Ptr("flow"), Picked: []string{"Flow B"}})
		answered := testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == place.tile && m.Answers != nil && len(m.Answers.Drafts) == 1
		})
		if got := answered.Answers.Drafts[0].Picked; !slices.Equal(got, []string{"Flow B"}) {
			t.Fatalf("the panel's view holds the draft %v, want Flow B", got)
		}

		w.awaitArmed(daemon.TileDocumentPollTimer)
		w.advance(time.Second)
		writeViewFolder(t, folder, map[string]string{"switcher.md": strings.Replace(switcherView, "Two key flows", "Three key flows", 1)})
		w.advance(time.Second)
		testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == place.tile && strings.Contains(m.Content, "Three key flows")
		})

		app.Send(protocol.AsksViewShowMessage{Cmd: protocol.CmdAsksViewShow})
		w.settle()
		mark := len(app.Received())
		writeViewFolder(t, folder, map[string]string{"switcher.md": switcherView})
		w.advance(time.Second)
		if pushed := markdownTileContents(app, mark, place.tile); len(pushed) != 0 {
			t.Fatalf("once the panel shows no view its place still got %v", markdownTileBodies(pushed))
		}
		refused := testworld.Request(app, protocol.ViewAnswerMessage{Cmd: protocol.CmdViewAnswer, RequestID: "after", DesktopID: place.desktop, TileID: place.tile, Answer: protocol.ViewAnswer{Part: protocol.Ptr("flow"), Picked: []string{"Flow A"}}},
			protocol.EventViewAnswerResult, func(r protocol.ViewAnswerResultMessage) bool { return r.RequestID == "after" })
		if refused.Success {
			t.Fatal("an answer at the panel's place was taken after the panel stopped showing the view")
		}
	})
}

func TestThePhoneSaysWhichOfAnAsksLinksAreViews(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	setSetting(t, app, "surfaces_enabled", "true")
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()
	folder := w.Path("docs")
	writeViewFolder(t, folder, map[string]string{"switcher.md": switcherView, "plan.md": "# The plan\n"})
	if _, err := cli.AskOpen("s1", "", "Try [the switcher](switcher.md) and read [the plan](plan.md).\n\n"+cacheAsk, "", folder); err != nil {
		t.Fatalf("ask: %v", err)
	}
	shown := phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 1 })[0]
	if !slices.Equal(shown.Views, []string{"switcher.md"}) || len(shown.Files) != 2 {
		t.Fatalf("the phone shows views %v and files %+v, want the switcher a view among both files", shown.Views, shown.Files)
	}
}
