package daemon_test

import (
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

const goModel = "opencode-go/deepseek-v4.1-flash"
const balanceModel = "opencode/deepseek-v4.1-flash"

func attnxConnection(t *testing.T, app *testworld.Peer, provider string) protocol.ChatConnection {
	t.Helper()
	for _, c := range testworld.ChatProvider(app, "", string(fakeagent.Attnx)).Connections {
		if c.ID == provider {
			return c
		}
	}
	t.Fatalf("no connection for %s", provider)
	return protocol.ChatConnection{}
}

func TestAttnxRefusesBeforeTakingWordsFromTheAppThePhoneOrADelegation(t *testing.T) {
	w, app := phoneWorld(t, fakeagent.Attnx)
	turnChatsOn(t, app, fakeagent.Attnx)
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Model = nil })
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	requireAttnxRefusal(t, app, session, "empty", "Choose a model for this chat")
	if sent := phone.submitToChat(session, "empty-phone", "stay here"); sent.Delivered || protocol.Deref(sent.Message) != "Choose a model for this chat on your computer. Your words stay here." {
		t.Fatalf("no model on phone: %+v, %q", sent, protocol.Deref(sent.Message))
	}
	requireTalked(t, "pick Claude", pickModel(t, app, session, "pick", claudeInAttnx, "high"))
	requireAttnxRefusal(t, app, session, "no-key", setting.AttnxAnthropicKey.Key)
	if sent := phone.submitToChat(session, "no-key-phone", "stay here"); sent.Delivered || !strings.Contains(protocol.Deref(sent.Message), setting.AttnxAnthropicKey.Key) {
		t.Fatalf("no key on phone: %+v, %q", sent, protocol.Deref(sent.Message))
	}
	for model, why := range map[string]string{"": "Choose a model for this chat", claudeInAttnx: "Not started. Claude Opus 5.6 needs Anthropic, and Attnx has no Anthropic key."} {
		request := brief(w.Path("shop"), "should not run")
		request.Agent = protocol.Ptr(string(fakeagent.Attnx))
		request.Kind = protocol.Ptr(protocol.SessionKindChat)
		if model != "" {
			request.Model = protocol.Ptr(model)
		}
		if launched, err := w.Client().Delegate(request); err == nil || !strings.Contains(err.Error(), why) {
			t.Fatalf("delegate with %q: %+v, %v, want %q", model, launched, err, why)
		}
	}
	if w.ACPReadCount(fakeagent.AttnxPrompt) != 0 {
		t.Fatal("a refused message reached Attnx")
	}
	requireTalked(t, "pick GPT", pickModel(t, app, session, "choose", terraInAttnx, ""))
	if got := answerTo(t, app, session, "hello", "hello"); got != "you said: hello" {
		t.Fatal(got)
	}
	if w.ACPReadCount(fakeagent.AttnxPrompt) != 1 {
		t.Fatal("words refused earlier reached Attnx after the choice")
	}
}

func TestTheModelPickedWhileAChatSwitchesToOrFromAttnxDecidesWhetherItTakesTheNextWords(t *testing.T) {
	w := newWorld(t, fakeagent.Attnx, fakeagent.Codex)
	app := w.App()
	session := attnxChatFake().idle(t, w, app)
	setSetting(t, app, setting.AttnxOpenCodeKey.Key, "subscribed")
	w.awaitJobsSettled()
	requireTalked(t, "pick Go", pickModel(t, app, session, "go", goModel, ""))
	turnEnded(app, session, sendToChat(t, app, session, "hit-limit", fmt.Sprintf("limit %d", w.now().Add(time.Hour).UnixMilli())))
	w.AwaitACPRead(fakeagent.AttnxPrompt)
	requireTalked(t, "pick Terra", pickModel(t, app, session, "terra", terraInAttnx, ""))
	held, release := attnxChatFake().held(t)
	sendToChat(t, app, session, "one", held)
	w.AwaitACPRead(fakeagent.AttnxPrompt)
	requireTalked(t, "pick Codex while Attnx works", pickHarnessModel(t, app, session, "pick-codex", fakeagent.Codex, "gpt-6.2-astra"))
	sendToChat(t, app, session, "for-codex", "model")
	mark := app.EventCount()
	release()
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.Agent == string(fakeagent.Codex) })
	requireTold(t, "Codex", w.AwaitACPRead(acpPrompt).Text, nil, nil, "model")
	if rows := rowTexts(turnRows(t, app, session, mark)); !slices.Contains(rows, "assistant: on gpt-6.2-astra at low") {
		t.Fatal(rows)
	}

	held, release = acpChatFake(fakeagent.Codex).held(t)
	sendToChat(t, app, session, "two", held)
	w.AwaitACPRead(acpPrompt)
	requireTalked(t, "pick Claude in Attnx while Codex works", pickHarnessModel(t, app, session, "pick-claude", fakeagent.Attnx, claudeInAttnx))
	requireAttnxRefusal(t, app, session, "no-key", setting.AttnxAnthropicKey.Key)
	requireTalked(t, "pick Go while Codex works", pickHarnessModel(t, app, session, "pick-go", fakeagent.Attnx, goModel))
	requireAttnxRefusal(t, app, session, "limit", "OpenCode Go is at its limit.")
	requireTalked(t, "send anyway", talkToChat(app, "for-attnx", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "for-attnx", SessionID: protocol.SessionID(session), Text: "back to you", SendAnyway: protocol.Ptr(true)}))
	mark = app.EventCount()
	release()
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.Agent == string(fakeagent.Attnx) })
	requireTold(t, "Attnx", w.AwaitACPRead(fakeagent.AttnxPrompt).Text, nil, []string{"do not send"}, "back to you")
	requireAttnxRefusal(t, app, session, "still-limited", "OpenCode Go is at its limit.")
}

func TestAnAttnxRoutineAndItsBotStopWhenTheirModelCannotAnswer(t *testing.T) {
	w, app := attnxWithNoKey(t)
	turnBotsOn(t, app)
	setSetting(t, app, "new_chat_harness", string(fakeagent.Attnx))
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-attnx")
	r := &routineWorld{world: w, t: t, app: app, cli: w.Client()}
	r.bot = runBot[protocol.Bot](t, r.cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	session := string(r.bot.SessionID)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	refused := func(name, bot, routine string) {
		t.Helper()
		requireAttnxRefusal(t, app, session, name, bot)
		rent := r.hourly(name, "Check the rent.")
		_ = r.cli.RunCommand("routine run", "", command.RoutineRunArgs{Bot: "Ledger", Routine: name}, &protocol.RoutineRun{})
		failed := r.awaitRun(rent.ID, "failed", func(run protocol.RoutineRun) bool { return run.State == "failed" })
		if got := protocol.Deref(failed.Line); !strings.Contains(got, "Not started. "+routine) || w.ACPReadCount(fakeagent.AttnxPrompt) != 0 {
			t.Fatalf("%s: %q, %d prompts", name, got, w.ACPReadCount(fakeagent.AttnxPrompt))
		}
	}
	const choose = "Choose a model for this chat"
	refused("No model", choose, choose)
	requireTalked(t, "pick Claude", pickModel(t, app, session, "pick-claude", claudeInAttnx, "high"))
	refused("No key", setting.AttnxAnthropicKey.Key, "Claude Opus 5.6 needs Anthropic, and Attnx has no Anthropic key.")
	signInToAttnx(t, app)
	w.awaitJobsSettled()
	requireTalked(t, "pick GPT", pickModel(t, app, session, "pick-gpt", "openai/gpt-6.2-sol", ""))
	w.EndAttnxSignIn()
	if result := harnessCatalog(app, string(fakeagent.Attnx), protocol.SessionKindChat, true); !result.Success {
		t.Fatal(protocol.Deref(result.Error))
	}
	const ended = "The sign-in with ChatGPT has ended"
	refused("Ended sign-in", ended, ended)
}

func TestAnOpenAIKeyThatMayNotListModelsStillRunsThemAfterRefresh(t *testing.T) {
	w, app := attnxWithNoKey(t)
	reply := trySetSetting(app, setting.AttnxOpenAIKey.Key, fakeagent.FakeAttnxRestrictedKey)
	if !protocol.Deref(reply.Success) || protocol.Deref(reply.Notice) != "OpenAI knows this key, but the key may not list models. Only an answer shows which models it can use." {
		t.Fatalf("restricted key: %q, %q", protocol.Deref(reply.Notice), protocol.Deref(reply.Error))
	}
	w.awaitJobsSettled()
	fresh := harnessCatalog(app, "attnx", protocol.SessionKindChat, true)
	if !fresh.Success || !slices.ContainsFunc(fresh.Models, func(m protocol.HarnessModel) bool { return m.ID == terraInAttnx && m.Access == "supported" }) {
		t.Fatalf("Terra after OpenAI refused to list the models: %+v, %q", fresh.Models, protocol.Deref(fresh.Error))
	}
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat)
	if got := answerTo(t, app, session, "after-401", "model"); got != "on "+terraInAttnx+" at default" {
		t.Fatal(got)
	}
}

func TestAttnxChecksEachKeyBeforeSavingAndShowsWhoPays(t *testing.T) {
	w, app := attnxWithNoKey(t)
	for _, tc := range []struct{ name, key string }{{"OpenAI", setting.AttnxOpenAIKey.Key}, {"Anthropic", setting.AttnxAnthropicKey.Key}, {"OpenCode", setting.AttnxOpenCodeKey.Key}} {
		for key, reason := range map[string]string{"wrong": tc.name + " refused this key: Invalid credential. Nothing is saved.", "offline": " cannot reach " + tc.name + ". Nothing is saved.", "regional": tc.name + " answered 403. Nothing is saved."} {
			reply := trySetSetting(app, tc.key, key)
			if protocol.Deref(reply.Success) || !strings.Contains(protocol.Deref(reply.Error), reason) || protocol.Deref(attnxConnection(t, app, strings.ToLower(tc.name)).KeySet) {
				t.Fatalf("setting %s to %s: %q, want %q and no key saved", tc.key, key, protocol.Deref(reply.Error), reason)
			}
		}
	}
	key := setting.AttnxOpenCodeKey.Key
	reply := trySetSetting(app, key, "balance")
	if !protocol.Deref(reply.Success) || protocol.Deref(reply.Notice) != "OpenCode accepted the key. It has no Go plan. Its models are paid from your balance, and only an answer shows if there is credit." {
		t.Fatalf("balance: %q, %q", protocol.Deref(reply.Notice), protocol.Deref(reply.Error))
	}
	if got := attnxConnection(t, app, "opencode"); got.State != "connected" || protocol.Deref(got.Payer) != "OpenCode balance" || !protocol.Deref(got.KeySet) {
		t.Fatalf("balance: %+v", got)
	}
	if refused := trySetSetting(app, key, "wrong"); protocol.Deref(refused.Success) {
		t.Fatal("replaced a good key with a bad one")
	}
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Model = protocol.Ptr(balanceModel) })
	if got := answerTo(t, app, session, "balance", "model"); got != "on "+balanceModel+" at default" {
		t.Fatal(got)
	}
	if !slices.Contains(w.AwaitACPRead(fakeagent.AttnxOpen).Env, "OPENCODE_API_KEY=balance") {
		t.Fatal("the last good key did not reach Attnx")
	}
	requireTalked(t, "choose Go", pickModel(t, app, session, "choose", goModel, ""))
	requireAttnxRefusal(t, app, session, "go", "no Go plan")
	reply = trySetSetting(app, key, "subscribed")
	if protocol.Deref(reply.Notice) != "OpenCode accepted the key. It has a Go plan." {
		t.Fatalf("Go: %q, %q", protocol.Deref(reply.Notice), protocol.Deref(reply.Error))
	}
	if got := attnxConnection(t, app, "opencode"); protocol.Deref(got.Payer) != "OpenCode Go" || len(got.Limits) != 3 || got.Limits[1].Percent != 14 {
		t.Fatalf("Go: %+v", got)
	}
	if got := answerTo(t, app, session, "subscribed", "model"); got != "on "+goModel+" at default" {
		t.Fatal(got)
	}
	if !slices.Contains(w.AwaitACPRead(fakeagent.AttnxOpen).Env, "OPENCODE_API_KEY=subscribed") {
		t.Fatal("Attnx did not change keys")
	}
	setSetting(t, app, key, "")
	requireAttnxRefusal(t, app, session, "removed", key)
}

func TestTheAppKeepsWorkingWhileAttnChecksAKeyAndARemovalWaitsForTheSave(t *testing.T) {
	prepared := prepareWorld(t, fakeagent.Attnx)
	asked, release := make(chan struct{}), make(chan struct{})
	prepared.ServeAttnxProviders(func(_ http.ResponseWriter, r *http.Request) bool {
		if r.Header.Get("Authorization") == "Bearer slow" {
			close(asked)
			select {
			case <-release:
			case <-r.Context().Done():
			}
		}
		return false
	})
	w := &world{World: setWorldEnv(t, prepared)}
	w.start()
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	setSetting(t, app, setting.AttnxChatEnabled.Key, "true")
	key := setting.AttnxOpenAIKey.Key
	app.Send(protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: key, Value: "slow", RequestID: protocol.Ptr("save")})
	<-asked
	app.Send(protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: key, Value: "", RequestID: protocol.Ptr("remove")})
	homeSettings(app)
	close(release)
	for _, want := range []string{"save", "remove"} {
		reply := testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
			return protocol.Deref(m.ChangedKey) == key && m.RequestID != nil
		})
		if protocol.Deref(reply.RequestID) != want || !protocol.Deref(reply.Success) {
			t.Fatalf("want %s, got %q: %s", want, protocol.Deref(reply.RequestID), protocol.Deref(reply.Error))
		}
	}
	if protocol.Deref(attnxConnection(t, app, "openai").KeySet) {
		t.Fatal("the save overtook the removal")
	}
}

func TestChangingAnAttnxKeyDuringRefreshShowsTheNewPlanAtOnceAndRefreshesAgain(t *testing.T) {
	prepared := prepareWorld(t, fakeagent.Attnx)
	asked, release := make(chan struct{}), make(chan struct{})
	var subscribed atomic.Int32
	prepared.ServeAttnxProviders(func(_ http.ResponseWriter, r *http.Request) bool {
		if r.URL.Path == "/inference/go/v1/usage" && r.Header.Get("Authorization") == "Bearer subscribed" && subscribed.Add(1) == 2 {
			close(asked)
			select {
			case <-release:
			case <-r.Context().Done():
			}
		}
		return false
	})
	w := &world{World: setWorldEnv(t, prepared)}
	w.start()
	app := w.App()
	turnChatsOn(t, app, fakeagent.Attnx)
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat)
	turnEnded(app, session, sendToChat(t, app, session, "one", "hello"))
	w.awaitJobsSettled()
	w.DropACPReads(fakeagent.AttnxRefresh)
	key := setting.AttnxOpenCodeKey.Key
	setSetting(t, app, key, "subscribed")
	<-asked
	state := watchChat(t, app, session, "while-refreshing", nil).awaitState(func(s protocol.ChatState) bool { return s.ContextWindow != nil })
	if got := protocol.Deref(state.CompactThreshold); got != 272_000 {
		t.Fatalf("the compaction point during a refresh is %d", got)
	}
	if got := attnxConnection(t, app, "opencode"); protocol.Deref(got.Payer) != "OpenCode Go" || len(got.Limits) != 3 {
		t.Fatalf("before the refresh answered: %+v", got)
	}
	setSetting(t, app, key, "balance")
	checkBalance := func() {
		t.Helper()
		if got := attnxConnection(t, app, "opencode"); protocol.Deref(got.Payer) != "OpenCode balance" || len(got.Limits) != 0 {
			t.Fatalf("after replacing the key: %+v", got)
		}
	}
	checkBalance()
	close(release)
	if refreshed := w.AwaitACPRead(fakeagent.AttnxRefresh); !slices.Contains(refreshed.Env, "OPENCODE_API_KEY=balance") {
		t.Fatal("Attnx did not refresh with the replacement key")
	}
	w.awaitJobsSettled()
	checkBalance()
}

func TestAttnxRenewsBehindTheStoredListAndEveryTwelveHours(t *testing.T) {
	prepared := prepareWorld(t, fakeagent.Attnx)
	var hold atomic.Bool
	asked, release := make(chan struct{}), make(chan struct{})
	prepared.ServeAttnxProviders(func(_ http.ResponseWriter, r *http.Request) bool {
		if r.URL.Path == "/inference/go/v1/usage" && hold.Swap(false) {
			close(asked)
			select {
			case <-release:
			case <-r.Context().Done():
			}
		}
		return false
	})
	w := &world{World: setWorldEnv(t, prepared)}
	w.start()
	app := w.App()
	turnChatsOn(t, app, fakeagent.Attnx)
	setSetting(t, app, setting.AttnxOpenCodeKey.Key, "subscribed")
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat)
	w.awaitJobsSettled()
	offered := func(result protocol.HarnessModelsResultMessage, want bool) {
		t.Helper()
		found := slices.IndexFunc(result.Models, func(m protocol.HarnessModel) bool { return m.ID == terraInAttnx })
		if !result.Success || (found >= 0) != want {
			t.Fatalf("Terra listed=%t, want %t: %+v, %q", found >= 0, want, result.Models, protocol.Deref(result.Error))
		}
		if found >= 0 {
			model := result.Models[found]
			if model.Price == nil || model.Price.Input != 1 || protocol.Deref(model.ContextWindow) != 1050000 || model.More == nil {
				t.Fatalf("missing facts for Terra: %+v", model)
			}
		}
	}
	catalog := func() protocol.HarnessModelsResultMessage {
		return harnessCatalog(app, "attnx", protocol.SessionKindChat, false)
	}
	offered(catalog(), true)
	if err := os.WriteFile(filepath.Join(w.Dir, "bin", "attnx-next"), []byte(terraInAttnx), 0600); err != nil {
		t.Fatal(err)
	}
	hold.Store(true)
	before := w.ACPReadCount(fakeagent.AttnxRefresh)
	mark := app.EventCount()
	offered(testworld.Request(app, protocol.HarnessModelsMessage{Cmd: protocol.CmdHarnessModels, Harness: "attnx", Kind: protocol.SessionKindChat, RequestID: "renew", Renew: protocol.Ptr(true)}, protocol.EventHarnessModelsResult, func(r protocol.HarnessModelsResultMessage) bool { return r.RequestID == "renew" }), true)
	<-asked
	offered(catalog(), true)
	close(release)
	changed := func(mark int) {
		t.Helper()
		testworld.AwaitSince(app, mark, protocol.EventHarnessModelsChanged, func(m protocol.HarnessModelsChangedMessage) bool { return m.Harness == "attnx" })
	}
	changed(mark)
	offered(catalog(), false)
	requireAttnxRefusal(t, app, session, "gone", "no longer offered")
	mark = app.EventCount()
	w.clock.Advance(11 * time.Hour)
	if got := w.ACPReadCount(fakeagent.AttnxRefresh) - before; got != 1 {
		t.Fatalf("before 12 hours: %d refreshes, want only the one requested", got)
	}
	w.clock.Advance(time.Hour)
	changed(mark)
	if got := w.ACPReadCount(fakeagent.AttnxRefresh) - before; got != 2 {
		t.Fatalf("after 12 hours: %d refreshes, want two", got)
	}
	w.DropACPReads(fakeagent.AttnxRefresh)
	w.restart()
	app = w.App()
	if refreshed := w.AwaitACPRead(fakeagent.AttnxRefresh); !slices.Contains(refreshed.Env, "OPENCODE_API_KEY=subscribed") {
		t.Fatal("the daemon did not refresh with the saved key at startup")
	}
	requireAttnxRefusal(t, app, session, "still-gone", "no longer offered")
}

func TestAnOpenCodeGoCallReportsTheListPriceAndTheChargeButTheSessionDoesNotGuessItsCost(t *testing.T) {
	w, app := attnxWithNoKey(t)
	setSetting(t, app, setting.AttnxOpenCodeKey.Key, "subscribed")
	setAnalyticsEnabled(app, "true")
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Model = protocol.Ptr(goModel) })
	turnEnded(app, session, sendToChat(t, app, session, "one", "hello"))
	if usage := awaitUsageTokens(app, session, 15); !usage.HasUnpricedUsage || usage.CostUsd != nil {
		t.Fatalf("unpriced Go usage: %+v", usage)
	}
	requireTalked(t, "pick balance", pickModel(t, app, session, "balance", balanceModel, ""))
	turnEnded(app, session, sendToChat(t, app, session, "two", "hello"))
	requireTalked(t, "pick Go", pickModel(t, app, session, "plan", goModel, ""))
	setSetting(t, app, "session_cost.price.deepseek-v4.1-flash", `{"input_usd_per_mtok":2,"output_usd_per_mtok":4,"cache_read_usd_per_mtok":1,"cache_write_5m_usd_per_mtok":1,"cache_write_1h_usd_per_mtok":1}`)
	turnEnded(app, session, sendToChat(t, app, session, "three", "hello"))
	var calls []map[string]any
	for _, record := range streamOutbox(t, app, analytics.StreamRun) {
		if record.Name == "agent_model_call" {
			var call map[string]any
			if err := json.Unmarshal(record.Props, &call); err != nil {
				t.Fatal(err)
			}
			calls = append(calls, call)
		}
	}
	hasCall := func(model, payer string, price, charged float64) bool {
		return slices.ContainsFunc(calls, func(call map[string]any) bool {
			return call["model"] == model && call["payer"] == payer && call["usd"] == price && call["provider_usd"] == charged
		})
	}
	const override = (10*2 + 5*4 + 3 + 2) / 1_000_000.0
	if len(calls) != 3 || !hasCall(goModel, "go", 0.023, 0) || !hasCall(balanceModel, "balance", 0.016, 0.016) || !hasCall(goModel, "go", override, 0) {
		t.Fatalf("want list price, reported cost, and price override: %v", calls)
	}
}

func TestAnAttnxChatCompactsWhereItsOwnProviderSaysWhenTwoOfferTheModel(t *testing.T) {
	w, app := attnxWithNoKey(t)
	setSetting(t, app, setting.AttnxOpenCodeKey.Key, "subscribed")
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Model = protocol.Ptr(goModel) })
	compactsAt := func(turn string, want int) {
		t.Helper()
		turnEnded(app, session, sendToChat(t, app, session, turn, "hello"))
		state := watchChat(t, app, session, "after-"+turn, nil).awaitState(func(s protocol.ChatState) bool { return s.ContextWindow != nil })
		if got := protocol.Deref(state.CompactThreshold); got != want {
			t.Fatalf("on %s the chat shows that it compacts at %d, want %d", protocol.Deref(state.Model.Model), got, want)
		}
	}
	compactsAt("go", 110_000)
	requireTalked(t, "pick balance", pickModel(t, app, session, "balance", balanceModel, ""))
	compactsAt("balance", 100_000)
}

func TestAnAttnxLimitFollowsOnlyGoUntilTheResetUnlessTheUserSendsAnyway(t *testing.T) {
	w, app := phoneWorld(t, fakeagent.Attnx)
	turnChatsOn(t, app, fakeagent.Attnx)
	setSetting(t, app, setting.AttnxOpenCodeKey.Key, "rounded-up")
	w.awaitJobsSettled()
	if c := attnxConnection(t, app, "opencode"); len(c.Limits) != 3 || c.Limits[0].Percent != 99 || c.Message != nil {
		t.Fatalf("status ok, even when the percentage rounded to 100: %+v", c)
	}
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Model = protocol.Ptr(goModel) })
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	reset := w.now().Add(time.Hour)
	rows := turnRows(t, app, session, sendToChat(t, app, session, "one", fmt.Sprintf("limit %d", reset.UnixMilli())))
	if end := rows[len(rows)-1]; end.failed().Kind != protocol.ChatFailureKindRateLimited {
		t.Fatalf("end: %+v", end)
	}
	requireAttnxRefusal(t, app, session, "two", "OpenCode Go is at its limit.")
	if reply := phone.submitToChat(session, "phone", "again"); reply.Delivered || !strings.HasSuffix(protocol.Deref(reply.Message), "To answer with another model, open this chat on your computer.") {
		t.Fatalf("phone: %q", protocol.Deref(reply.Message))
	}
	if got := w.ACPReadCount(fakeagent.AttnxPrompt); got != 1 {
		t.Fatalf("%d prompts after two refusals", got)
	}
	mark := app.EventCount()
	requireTalked(t, "send anyway", talkToChat(app, "three", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "three", SessionID: protocol.SessionID(session), Text: "once", SendAnyway: protocol.Ptr(true)}))
	if shown := rowTexts(turnRows(t, app, session, mark)); !slices.Contains(shown, "assistant: you said: once") {
		t.Fatal(shown)
	}
	requireAttnxRefusal(t, app, session, "four", "OpenCode Go is at its limit.")
	requireTalked(t, "choose balance", pickModel(t, app, session, "balance", balanceModel, ""))
	runsOn := func(request, model string) {
		t.Helper()
		rows := turnRows(t, app, session, sendToChat(t, app, session, request, "model"))
		if got, want := rows[len(rows)-1].Text, "on "+model+" at default"; got != want {
			t.Fatalf("%s: the turn ended with %q, want %q", request, got, want)
		}
	}
	runsOn("five", balanceModel)
	requireTalked(t, "choose Go", pickModel(t, app, session, "back", goModel, ""))
	w.clock.Advance(time.Hour)
	runsOn("six", goModel)
	rows = turnRows(t, app, session, sendToChat(t, app, session, "seven", "notOffered"))
	if end := rows[len(rows)-1]; end.failed().Kind != protocol.ChatFailureKindModelNotOffered {
		t.Fatalf("end: %+v", end)
	}
	requireAttnxRefusal(t, app, session, "eight", "no longer offered")
	if result := harnessCatalog(app, "attnx", protocol.SessionKindChat, true); !result.Success {
		t.Fatal(protocol.Deref(result.Error))
	}
	runsOn("nine", goModel)
}

func TestAnOpenCodeGoLimitOnAnotherDayNamesTheDateAndOnlyTheSenderHearsTheMessageWasNotSent(t *testing.T) {
	w, app := attnxWithNoKey(t)
	setSetting(t, app, setting.AttnxOpenCodeKey.Key, "subscribed")
	w.awaitJobsSettled()
	session := w.Spawn(app, fakeagent.Attnx, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) { m.Model = protocol.Ptr(goModel) })
	reset := w.now().Add(48 * time.Hour)
	turnEnded(app, session, sendToChat(t, app, session, "one", fmt.Sprintf("limit %d", reset.UnixMilli())))
	fact := "OpenCode Go is at its limit. It resets at " + reset.Local().Format("15:04 on 2006-01-02") + ". If Use balance is on in OpenCode Console, OpenCode takes it from your balance."
	if got := protocol.Deref(attnxConnection(t, app, "opencode").Message); got != fact {
		t.Fatalf("the provider shows %q, want %q", got, fact)
	}
	requireAttnxRefusal(t, app, session, "two", fact+" Your message is not sent.")
	request := brief(w.Path("shop"), "should not run")
	request.Agent = protocol.Ptr(string(fakeagent.Attnx))
	request.Kind = protocol.Ptr(protocol.SessionKindChat)
	request.Model = protocol.Ptr(goModel)
	if _, err := w.Client().Delegate(request); err == nil || !strings.Contains(err.Error(), "Not started. "+fact) || strings.Contains(err.Error(), "Your message") {
		t.Fatalf("delegation at the limit: %v", err)
	}
	if got := w.ACPReadCount(fakeagent.AttnxPrompt); got != 1 {
		t.Fatalf("%d prompts after two refusals", got)
	}
}
