package daemon_test

import (
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

func machineWithoutAttnx(t *testing.T, newest string) (*world, *testworld.Peer, *testworld.AttnxReleases) {
	t.Helper()
	w := &world{World: prepareWorld(t, fakeagent.Attnx)}
	releases := w.ServeAttnxReleases(newest)
	w.LeaveOutAgent("ATTN_ATTNX_CHAT_EXECUTABLE")
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	setSetting(t, app, setting.AttnxChatEnabled.Key, "true")
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-attnx")
	return w, app, releases
}

func downloadAttnx(t *testing.T, app *testworld.Peer) *protocol.ChatInstall {
	t.Helper()
	ended := testworld.AwaitChatInstall(app, testworld.SendChatInstall(app, "", string(fakeagent.Attnx), false))
	if !ended.Success {
		t.Fatalf("the download of attnx was refused: %q", protocol.Deref(ended.Error))
	}
	return ended.Install
}

func TestAttnMovesToTheNextAttnxByItselfAndAnOpenChatFollowsOnceItsRunHasEnded(t *testing.T) {
	w, app, releases := machineWithoutAttnx(t, "1.0.0")
	agent := string(fakeagent.Attnx)
	if before := testworld.ChatProvider(app, "", agent); before.Status != protocol.ChatProviderStatusNotInstalled || !protocol.Deref(before.CanInstall) || protocol.Deref(before.Version) != "1.0.0" {
		t.Fatalf("on a machine without attnx it lists as %+v, want not_installed, which attn can download at 1.0.0", before)
	}
	if ended := downloadAttnx(t, app); ended.Phase != protocol.ChatInstallPhaseSucceeded {
		t.Fatalf("the download ended as %+v", ended)
	}
	releases.AwaitDownload()
	if has := testworld.ChatProvider(app, "", agent); has.Status != protocol.ChatProviderStatusReady || protocol.Deref(has.Version) != "1.0.0" || has.Update != nil || !protocol.Deref(has.CanRemove) {
		t.Fatalf("after the download attnx lists as %+v, want ready at 1.0.0", has)
	}

	fake := attnxChatFake()
	session := fake.idle(t, w, app)
	words, release := fake.held(t)
	run := sendToChat(t, app, session, "words-1", words)
	fake.prompted(t, w, session)

	w.awaitJobsSettled()
	releases.Publish("1.1.0", 1)
	mark := app.EventCount()
	w.DropACPReads(fakeagent.AttnxRefresh)
	w.clock.Advance(6 * time.Hour)
	if moved := releases.AwaitDownload(); moved != "1.1.0" {
		t.Fatalf("attn downloaded %s, want 1.1.0", moved)
	}
	testworld.AwaitSince(app, mark, protocol.EventHarnessModelsChanged, func(m protocol.HarnessModelsChangedMessage) bool { return m.Harness == agent })
	if refreshed := w.AwaitACPRead(fakeagent.AttnxRefresh); !slices.Contains(refreshed.Env, testworld.AttnxReleaseEnv+"=1.1.0") || !slices.Contains(refreshed.Env, "OPENAI_API_KEY=sk-attnx") {
		t.Fatal("the installed version did not refresh its catalog with the key")
	}
	if has := testworld.ChatProvider(app, "", agent); protocol.Deref(has.Version) != "1.1.0" || has.Update != nil {
		t.Fatalf("after the next release attnx lists as %+v, want it at 1.1.0", has)
	}

	release()
	if shown := rowTexts(turnRows(t, app, session, run)); slices.ContainsFunc(shown, func(row string) bool { return strings.HasPrefix(row, "notice: ") }) {
		t.Fatalf("the chat that was open shows %q, want its run to end undisturbed", shown)
	}
	if got := answerTo(t, app, session, "words-2", "and now?"); got != "you said: and now?" {
		t.Fatalf("after the update the open chat answered %q", got)
	}
	if started := w.ACPReadCount(fakeagent.AttnxOpen); started != 2 {
		t.Fatalf("attn started attnx %d times for the open chat, want once for each release", started)
	}
	for _, version := range []string{"1.0.0", "1.1.0"} {
		if env := w.AwaitACPRead(fakeagent.AttnxOpen).Env; !slices.Contains(env, testworld.AttnxReleaseEnv+"="+version) {
			t.Fatalf("the open chat did not run on attnx %s when it was the newest", version)
		}
	}
}

func TestAnOpenAttnxChatFollowsAnUpdateOnlyOnceItsCommandInTheBackgroundHasEnded(t *testing.T) {
	w, app, releases := machineWithoutAttnx(t, "1.0.0")
	downloadAttnx(t, app)
	session := attnxChatFake().idle(t, w, app)
	command, ends := leavesACommand(t, app, session, "words-1")

	releases.Publish("1.1.0", 1)
	downloadAttnx(t, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	answerTo(t, app, session, "words-2", "how is it going?")
	if started := w.ACPReadCount(fakeagent.AttnxOpen); started != 1 {
		t.Fatalf("attn started attnx %d times while its command ran, want once", started)
	}
	ends()
	screen.awaitRow(func(r chatRow) bool {
		return r.Event == "background" && r.Text == "Finished in the background: "+command
	})
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "the command ended: done" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	answerTo(t, app, session, "words-3", "and now?")
	if started := w.ACPReadCount(fakeagent.AttnxOpen); started != 2 {
		t.Fatalf("once its command had ended attn had started attnx %d times, want again for the new release", started)
	}
}

func TestAnAttnxReleaseThatAttnCannotUseLeavesTheOneItHas(t *testing.T) {
	_, app, releases := machineWithoutAttnx(t, "1.0.0")
	agent := string(fakeagent.Attnx)
	if ended := downloadAttnx(t, app); ended.Phase != protocol.ChatInstallPhaseSucceeded {
		t.Fatalf("the download ended as %+v", ended)
	}
	for _, refused := range []struct {
		version  string
		protocol int
		corrupt  bool
		why      string
	}{
		{version: "1.1.0", protocol: 1, corrupt: true, why: "digest"},
		{version: "2.0.0", protocol: 2, why: "attnx 2.0.0 needs another version of attn"},
	} {
		releases.Publish(refused.version, refused.protocol)
		if refused.corrupt {
			releases.Corrupt(refused.version)
		}
		if ended := downloadAttnx(t, app); ended.Phase != protocol.ChatInstallPhaseFailed || !strings.Contains(protocol.Deref(ended.Message), refused.why) {
			t.Fatalf("the download of %s ended as %+v, want it failed for %q", refused.version, ended, refused.why)
		}
		if has := testworld.ChatProvider(app, "", agent); has.Status != protocol.ChatProviderStatusReady || protocol.Deref(has.Version) != "1.0.0" {
			t.Fatalf("after %s failed attnx lists as %+v, want it still ready at 1.0.0", refused.version, has)
		}
	}
}
