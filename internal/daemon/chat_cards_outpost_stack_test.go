package daemon_test

import (
	"os"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestModulesCardPlacedFromAChatOnAnOutpostByCommandAndByToolIsInThatChatWithItsSubject(t *testing.T) {
	requireModuleChecker(t)
	home := testworld.NewStack(t)
	home.Vars = append(home.Vars, "ATTN_MODULE_CHECK_BIN="+os.Getenv("ATTN_MODULE_CHECK_BIN"))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	app, cli := pair.App, home.Client()
	awaitOutpostInSync(app, pair.Host)
	there := outpost.App()
	setSetting(t, app, "modules_enabled", "true")
	setSetting(t, app, "chat_agents_enabled", "true")
	testworld.Await(there, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return m.Settings["chat_agents_enabled"] == "true"
	})
	session := home.Spawn(app, fakeagent.Codex, outpost.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		inChat(m)
		m.Host = protocol.Ptr(pair.Host)
	})
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	notesModule(t, cli, session)
	var planted protocol.SeedPlantResult
	if err := cli.RunCommand("seed plant", protocol.SessionID(session), command.SeedPlantArgs{Title: "Clean up the flaky tests"}, &planted); err != nil {
		t.Fatalf("seed plant: %v", err)
	}
	subject := `{"seed":"` + planted.ID + `"}`

	turnRows(t, app, session, sendToChat(t, app, session, "words-1", "run attn chat place notes/pinned --subject '"+subject+"' --text 'Pinned by command'"))
	rows := turnRows(t, app, session, sendToChat(t, app, session, "words-2", "record return chat_place({card: \"notes/pinned\", subject: "+subject+", text: \"Pinned by the tool\"})"))

	var placed []string
	for _, r := range rows {
		if r.Tag == "card" {
			placed = append(placed, r.Module+"/"+r.Screen+" "+string(r.CardSubject)+" "+r.Text)
		}
	}
	want := []string{"notes/pinned " + subject + " Pinned by command", "notes/pinned " + subject + " Pinned by the tool"}
	if !slices.Equal(placed, want) {
		t.Fatalf("the outpost's chat holds the cards %q, want %q", placed, want)
	}
}
