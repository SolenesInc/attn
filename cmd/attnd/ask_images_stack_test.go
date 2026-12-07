package main_test

import (
	"bytes"
	"encoding/base64"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnAsksImagesFromAnOutpostAgentsToolOrCLIShowAtTheHomeAfterTheSourceIsGone(t *testing.T) {
	t.Parallel()
	o := newOutpostTools(t, fakeagent.Claude)
	turnAsksOn(o.pair.App)
	shop := o.outpost.Path("shop")
	shot := writeImage(t, filepath.Join(shop, "shots", "before.png"), 2048)
	asker, claude := o.spawn(fakeagent.Claude, shop)
	terminal := o.pair.App.Terminal(asker)
	tools := claudeToolEndpoint(t, claude)

	question := "\n\n:::question\nShip it?\n- [ ] Yes\n- [ ] No\n:::\n"
	asks := map[string]string{}
	for _, markdown := range []string{
		"Relative: ![before](shots/before.png)" + question,
		"Absolute: ![before](" + filepath.Join(shop, "shots", "before.png") + ")" + question,
	} {
		var asked protocol.Ask
		tools.structured(t, "ask", map[string]any{"markdown": markdown}, &asked)
		asks[markdown] = asked.ID
	}
	askFile := filepath.Join(shop, "ask.md")
	writeAskFile(t, askFile, "The banner overlaps the tabs:\n\n![before](shots/before.png)"+question)
	opened := o.outpost.Run(testworld.Invocation{Terminal: terminal, Args: []string{"ask", "--file", askFile, "--json"}})
	if opened.Code != 0 {
		t.Fatalf("ask from the outpost: %+v", opened)
	}
	var asked protocol.Ask
	opened.JSON(t, &asked)
	asks["attn ask --file "+askFile] = asked.ID
	missing := tools.call(t, "ask", map[string]any{"markdown": "Gone: ![gone](shots/gone.png)" + question})
	if want := filepath.Join(shop, "shots", "gone.png"); !missing.IsError || !strings.Contains(missing.Text, want) {
		t.Errorf("an ask showing a missing image answered error=%v %q, want a refusal naming %s", missing.IsError, missing.Text, want)
	}

	removeAll(t, shop)
	for from, id := range asks {
		if got := askImage(t, o.pair.App, id, filepath.Join(shop, "shots", "before.png")); !bytes.Equal(got, shot) {
			t.Fatalf("%q: the home shows %d bytes for the outpost's image after it was deleted, want its %d", from, len(got), len(shot))
		}
	}

	unknown := tools.call(t, "ask", map[string]any{"markdown": "About the work." + question, "seed": "s-nope00"})
	if want := "not_found: "; !unknown.IsError || !strings.HasPrefix(unknown.Text, want) || !strings.Contains(unknown.Text, "`seed_search({query: \"<words>\"})`") {
		t.Errorf("an ask about an unknown seed, refused by the home, answered error=%v %q, want the code %q and the seed_search call", unknown.IsError, unknown.Text, want)
	}
	writeAskFile(t, askFile, "About the work."+question)
	unknownFromCLI := o.outpost.Run(testworld.Invocation{Terminal: terminal, Args: []string{"ask", "--file", askFile, "--seed", "s-nope00"}})
	if want := "`attn seed search <words>` finds a seed"; unknownFromCLI.Code == 0 || !strings.Contains(unknownFromCLI.Stderr, want) {
		t.Errorf("attn ask about an unknown seed, refused by the home, answered code %d and %q, want a refusal that says: %s", unknownFromCLI.Code, unknownFromCLI.Stderr, want)
	}
	untended := tools.call(t, "ask", map[string]any{"markdown": "About the work." + question, "seed": o.seed})
	if want := "tend it first (`seed_tend({seed: \"" + o.seed + "\"})`)"; !untended.IsError || !strings.Contains(untended.Text, want) {
		t.Errorf("an ask about a seed nobody tends, refused by the home, answered error=%v %q, want it to name the call: %s", untended.IsError, untended.Text, want)
	}
}

const aboveTheDaemonsOwnFilesBelowTheLargeImage = 9 << 19

func TestAnImageCopyThatFailsPartwayIsNotShownAndIsRetriedOnTheNextStart(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	turnAsksOn(app)
	asker := s.Spawn(app, fakeagent.Claude, s.Path("work"))
	s.Launched(asker)
	small := writeImage(t, s.Path("work", "small.png"), 1024)
	large := writeImage(t, s.Path("work", "large.png"), ask.MaxImageBytes-1024)
	earlier, err := s.Client().AskOpen(protocol.SessionID(asker), "", "![small](small.png) ![large](large.png) ![later](later.png)\n", "", s.Path("work"))
	if err != nil {
		t.Fatal(err)
	}

	s.Stop()
	s.StartWritingFilesOfAtMost(aboveTheDaemonsOwnFilesBelowTheLargeImage)
	if partial := askImageResult(s.App(), earlier.ID, s.Path("work", "large.png")); partial.Success {
		t.Fatalf("with the disk refusing the large copy partway, the ask shows %d base64 bytes for it, want no image", len(protocol.Deref(partial.DataBase64)))
	}
	if got := askImage(t, s.App(), earlier.ID, s.Path("work", "small.png")); !bytes.Equal(got, small) {
		t.Fatalf("the small image shows %d bytes, want its %d", len(got), len(small))
	}
	later := writeImage(t, s.Path("work", "later.png"), 512)

	s.Stop()
	s.Start()
	removeAll(t, s.Path("work"))
	if got := askImage(t, s.App(), earlier.ID, s.Path("work", "large.png")); !bytes.Equal(got, large) {
		t.Fatalf("on the next start the large image shows %d bytes, want its %d", len(got), len(large))
	}
	if got := askImage(t, s.App(), earlier.ID, s.Path("work", "small.png")); !bytes.Equal(got, small) {
		t.Fatalf("on the next start the small image shows %d bytes, want its %d", len(got), len(small))
	}
	if got := askImage(t, s.App(), earlier.ID, s.Path("work", "later.png")); !bytes.Equal(got, later) {
		t.Fatalf("an image that appeared after a start shows %d bytes after the next, want its %d", len(got), len(later))
	}
}

func turnAsksOn(app *testworld.Peer) {
	testworld.Request(app, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: "asks_enabled", Value: "true", RequestID: protocol.Ptr("asks-on")},
		protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == "asks-on" })
}

func askImageResult(app *testworld.Peer, askID, path string) protocol.AskImageResultMessage {
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.AskImageMessage{Cmd: protocol.CmdAskImage, RequestID: requestID, AskID: askID, Path: path},
		protocol.EventAskImageResult, func(r protocol.AskImageResultMessage) bool { return r.RequestID == requestID })
}

func askImage(t *testing.T, app *testworld.Peer, askID, path string) []byte {
	t.Helper()
	result := askImageResult(app, askID, path)
	if !result.Success {
		t.Fatalf("image %s of %s: %s", path, askID, protocol.Deref(result.Error))
	}
	data, err := base64.StdEncoding.DecodeString(protocol.Deref(result.DataBase64))
	if err != nil {
		t.Fatal(err)
	}
	return data
}

func writeImage(t *testing.T, path string, size int) []byte {
	t.Helper()
	data := bytes.Repeat([]byte(filepath.Base(path)), size/len(filepath.Base(path))+1)[:size]
	writeAskFile(t, path, string(data))
	return data
}

func writeAskFile(t *testing.T, path, content string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
}

func removeAll(t *testing.T, path string) {
	t.Helper()
	if err := os.RemoveAll(path); err != nil {
		t.Fatal(err)
	}
}
