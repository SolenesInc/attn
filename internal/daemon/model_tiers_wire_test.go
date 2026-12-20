package daemon_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func harnessCatalog(app *testworld.Peer, harness string, kind protocol.SessionKind, refresh bool) protocol.HarnessModelsResultMessage {
	id := uuid.NewString()
	return testworld.Request(app, protocol.HarnessModelsMessage{Cmd: protocol.CmdHarnessModels, Harness: harness, Kind: kind, RequestID: id, Refresh: protocol.Ptr(refresh)},
		protocol.EventHarnessModelsResult, func(result protocol.HarnessModelsResultMessage) bool { return result.RequestID == id })
}

func TestModelTiersAndDefaultsFollowReportedOrderAndOverridesWithoutRediscovery(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	claude := harnessCatalog(app, "claude", protocol.SessionKindTerminal, false)
	if !claude.Success || len(claude.Models) != len(fakeagent.ClaudeModels) {
		t.Fatalf("Claude catalog = %+v, want the %d models its CLI reports", claude, len(fakeagent.ClaudeModels))
	}
	for index, reported := range fakeagent.ClaudeModels {
		offered := claude.Models[index]
		support := protocol.ModelCapabilitySupportUnsupported
		if reported.SupportsEffort {
			support = protocol.ModelCapabilitySupportSupported
		}
		if offered.ID != reported.Value || offered.EffortSupport != support || !slices.Equal(offered.EffortLevels, reported.SupportedEffortLevels) {
			t.Errorf("model at position %d = %+v, want %s with effort %s %v in harness reported order", index, offered, reported.Value, support, reported.SupportedEffortLevels)
		}
	}
	if claude.Models[0].Tier != nil || claude.Models[0].TierSource != protocol.ModelTierSourceAlias {
		t.Errorf("default alias = %+v, want no tier", claude.Models[0])
	}
	for index, tier := range []protocol.ModelTier{protocol.ModelTierDeep, protocol.ModelTierStandard, protocol.ModelTierLight} {
		model := claude.Models[index+1]
		if protocol.Deref(model.Tier) != tier || protocol.Deref(model.ShippedTier) != tier || model.TierSource != protocol.ModelTierSourceShipped {
			t.Errorf("model %s = %+v, want shipped %s", model.ID, model, tier)
		}
	}
	if protocol.Deref(claude.TierDefaults.Light) != "claude-haiku-fake" || protocol.Deref(claude.TierDefaults.Deep) != "claude-opus-fake" {
		t.Errorf("Claude defaults = %+v", claude.TierDefaults)
	}
	codex := harnessCatalog(app, "codex", protocol.SessionKindTerminal, false)
	if !codex.Success || protocol.Deref(codex.TierDefaults.Light) != "gpt-6-luna" || protocol.Deref(codex.TierDefaults.Standard) != "gpt-6.1-terra" || protocol.Deref(codex.TierDefaults.Deep) != "gpt-6.1-sol" {
		t.Errorf("Codex catalog = %+v", codex)
	}
	executable := filepath.Join(w.Dir, "bin", "claude")
	if err := os.Rename(executable, executable+"-saved"); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Rename(executable+"-saved", executable) })
	setSetting(t, app, "model_tier_overrides", `[{"harness":"claude","model":"claude-sonnet-fake","tier":"light"}]`)
	changed := harnessCatalog(app, "claude", protocol.SessionKindTerminal, false)
	if !changed.Success || protocol.Deref(changed.TierDefaults.Light) != "claude-sonnet-fake" || changed.Models[2].TierSource != protocol.ModelTierSourceOverride || protocol.Deref(changed.Models[2].ShippedTier) != protocol.ModelTierStandard {
		t.Fatalf("override without a discovery executable = %+v", changed)
	}
	setSetting(t, app, "model_tier_overrides", `[]`)
	reset := harnessCatalog(app, "claude", protocol.SessionKindTerminal, false)
	if !reset.Success || protocol.Deref(reset.TierDefaults.Light) != "claude-haiku-fake" || reset.Models[2].TierSource != protocol.ModelTierSourceShipped {
		t.Errorf("reset = %+v, want shipped tiers without rediscovery", reset)
	}
	if refreshed := harnessCatalog(app, "claude", protocol.SessionKindTerminal, true); refreshed.Success || refreshed.Error == nil {
		t.Errorf("refresh with missing executable = %+v, want discovery failure", refreshed)
	}
	if err := os.Rename(executable+"-saved", executable); err != nil {
		t.Fatal(err)
	}
	if recovered := harnessCatalog(app, "claude", protocol.SessionKindTerminal, false); !recovered.Success {
		t.Errorf("read after repair = %+v, want recovered discovery", recovered)
	}
}

func TestInvalidTierOverridesAreRefusedAndKeepTheSavedMapping(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	const saved = `[{"harness":"claude","model":"claude-sonnet-fake","tier":"light"}]`
	setSetting(t, app, "model_tier_overrides", saved)
	for _, raw := range []string{`null`, `{}`, `[{"harness":"claude","model":"sonnet","tier":"fast"}]`, `[{"harness":"claude","model":"sonnet","tier":"light","typo":true}]`, `[] []`} {
		refused := trySetSetting(app, "model_tier_overrides", raw)
		if protocol.Deref(refused.Success) || refused.Error == nil {
			t.Errorf("accepted %s: %+v", raw, refused)
		}
	}
	if actual := w.App().Initial.Settings["model_tier_overrides"]; actual != saved {
		t.Errorf("saved overrides = %v, want %s", actual, saved)
	}
}

func TestActivityUsesTheLightTierWhenModelDiscoveryFails(t *testing.T) {
	inProcess(t, needsTrace)
	w, app, _, session, agent := watchedActivityWorld(t)
	t.Setenv("ATTN_CLAUDE_EXECUTABLE", "")
	executable := filepath.Join(t.TempDir(), "failing-discovery")
	script := fmt.Sprintf("#!/bin/sh\nfor arg do\nif [ \"$arg\" = --permission-mode=dontAsk ]; then exec '%s' \"$@\"; fi\ndone\nexit 1\n", filepath.Join(w.Dir, "bin", "claude"))
	if err := fakeagent.WriteExecutable(executable, []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	setSetting(t, app, "claude_terminal_executable", executable)
	activityTurn(t, w, app, agent, session, "continue the tests", "The tests are running.")
	task := w.HeadlessTask()
	if task.Model != "haiku" {
		t.Errorf("activity with failed discovery used %q, want Claude Code's light tier", task.Model)
	}
	task.Answer("Running tests")
	awaitActivity(app, session, "Running tests")
}

func TestATierCallUsesTheSavedOverrideOnceAMissingExecutableReturns(t *testing.T) {
	for name, configured := range map[string]bool{"found on PATH": false, "configured as a path": true} {
		t.Run(name, func(t *testing.T) { tierCallAfterTheExecutableReturns(t, configured) })
	}
}

func tierCallAfterTheExecutableReturns(t *testing.T, configured bool) {
	w := &world{World: prepareWorld(t, fakeagent.Claude)}
	bin := filepath.Join(w.Dir, "bin")
	executable := ""
	if configured {
		executable = filepath.Join(bin, "claude")
	}
	t.Setenv("ATTN_CLAUDE_EXECUTABLE", executable)
	t.Setenv("PATH", bin+":/usr/bin:/bin")
	t.Setenv("ATTN_HEADLESS_TASKS", "on")
	w.start()
	app := w.TrustedApp()
	token := pairSenderInApp(t, w.Client(), app, "Tier recovery")
	setSetting(t, app, "model_tier_overrides", `[{"harness":"claude","model":"claude-sonnet-fake","tier":"light"}]`)
	const chosen = "claude-sonnet-fake"
	checkCatalog := func() {
		t.Helper()
		catalog := harnessCatalog(app, "claude", protocol.SessionKindTerminal, true)
		if !catalog.Success || protocol.Deref(catalog.TierDefaults.Light) != chosen {
			t.Fatalf("Settings refresh = %+v, want saved tier %q", catalog, chosen)
		}
	}
	call := func() string {
		t.Helper()
		conn, err := w.DialUnix()
		if err != nil {
			t.Fatal(err)
		}
		defer conn.Close()
		if err := conn.SetDeadline(time.Now().Add(fakeagent.HangGuard)); err != nil {
			t.Fatal(err)
		}
		msg := protocol.SenderModelCallMessage{
			Cmd: protocol.CmdSenderModelCall, Harness: protocol.Ptr("claude"),
			Input: "hello", LimitMs: int(fakeagent.HangGuard.Milliseconds()), Purpose: "test",
			SenderToken: token.Token, System: "Answer briefly.", Tier: protocol.Ptr(protocol.ModelTierLight),
		}
		if err := json.NewEncoder(conn).Encode(msg); err != nil {
			t.Fatal(err)
		}
		task := w.HeadlessTask()
		task.Answer("answered")
		var response protocol.Response
		if err := json.NewDecoder(conn).Decode(&response); err != nil {
			t.Fatal(err)
		}
		answer := response.SenderModelCallResult
		if !response.Ok || answer == nil || answer.Error != nil || protocol.Deref(answer.Text) != "answered" {
			t.Fatalf("paired call failed: %+v", response)
		}
		if task.Model != answer.Model {
			t.Fatalf("model selection in harness = %q, wire = %q", task.Model, answer.Model)
		}
		return answer.Model
	}
	checkCatalog()
	if model := call(); model != chosen {
		t.Fatalf("before failure, model = %q, want %q", model, chosen)
	}
	claude := filepath.Join(bin, "claude")
	if err := os.Rename(claude, claude+"-saved"); err != nil {
		t.Fatal(err)
	}
	if failed := harnessCatalog(app, "claude", protocol.SessionKindTerminal, true); failed.Success || failed.Error == nil {
		t.Fatalf("Settings refresh while Claude is absent = %+v, want failure", failed)
	}
	if err := os.Rename(claude+"-saved", claude); err != nil {
		t.Fatal(err)
	}
	for attempt := range 2 {
		if model := call(); model != chosen {
			t.Errorf("after executable recovery, call %d uses %q, want saved light override %q", attempt+1, model, chosen)
		}
	}
	checkCatalog()
	if model := call(); model != chosen {
		t.Errorf("after another Settings refresh, model = %q, want %q", model, chosen)
	}
}

func TestCodexModelsCarryTheDefaultEffortCodexReports(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	codex := harnessCatalog(w.App(), "codex", protocol.SessionKindTerminal, false)
	if !codex.Success || len(codex.Models) == 0 {
		t.Fatalf("Codex catalog = %+v, want its models", codex)
	}
	for _, m := range codex.Models {
		if protocol.Deref(m.DefaultEffort) != fakeagent.CodexDefaultEffort {
			t.Errorf("Codex model %s has default effort %q, want %q as model/list reports it", m.ID, protocol.Deref(m.DefaultEffort), fakeagent.CodexDefaultEffort)
		}
	}
}

func TestEachHarnessMarksTheModelItRunsWithNoModelNamed(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	defaults := func(models []protocol.HarnessModel) []string {
		var marked []string
		for _, m := range models {
			if protocol.Deref(m.Default) {
				marked = append(marked, m.ID)
			}
		}
		return marked
	}
	claude := harnessCatalog(w.App(), "claude", protocol.SessionKindTerminal, false)
	if got := defaults(claude.Models); !slices.Equal(got, []string{fakeagent.ClaudeDefaultModel}) {
		t.Errorf("Claude marks %v, want only %s, the model its settings run, over the recommended alias", got, fakeagent.ClaudeDefaultModel)
	}
	for _, m := range claude.Models {
		wantAlias, wantEffort := "", ""
		if m.ID == "default" {
			wantAlias = "claude-sonnet-fake"
		}
		if m.EffortSupport == protocol.ModelCapabilitySupportSupported {
			wantEffort = fakeagent.ClaudeDefaultEffort
		}
		if protocol.Deref(m.AliasOf) != wantAlias || protocol.Deref(m.DefaultEffort) != wantEffort {
			t.Errorf("Claude model %s aliases %q at default effort %q, want %q at %q", m.ID, protocol.Deref(m.AliasOf), protocol.Deref(m.DefaultEffort), wantAlias, wantEffort)
		}
	}
	codex := harnessCatalog(w.App(), "codex", protocol.SessionKindTerminal, false)
	if got := defaults(codex.Models); !slices.Equal(got, []string{fakeagent.CodexDefaultModel}) {
		t.Errorf("Codex marks %v, want only %s, the model/list default", got, fakeagent.CodexDefaultModel)
	}
}

func TestATierOverrideBelongsToTheAdapterWhoseModelItNames(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	type tiered struct {
		tier   protocol.ModelTier
		source protocol.ModelTierSource
	}
	tierOf := func(harness string, kind protocol.SessionKind, model string) tiered {
		t.Helper()
		catalog := harnessCatalog(app, harness, kind, false)
		for _, m := range catalog.Models {
			if m.ID == model {
				return tiered{protocol.Deref(m.Tier), m.TierSource}
			}
		}
		t.Fatalf("%s %s lists no %s: %+v", harness, kind, model, catalog)
		return tiered{}
	}
	shipped := func(tier protocol.ModelTier) tiered { return tiered{tier, protocol.ModelTierSourceShipped} }
	overridden := tiered{protocol.ModelTierDeep, protocol.ModelTierSourceOverride}
	for _, row := range []struct {
		name      string
		overrides string
		harness   string
		kind      protocol.SessionKind
		model     string
		want      tiered
	}{
		{"a chat on claude reads its chat adapter's override", `[{"harness":"claude","kind":"chat","model":"claude-haiku-fake","tier":"deep"}]`, "claude", protocol.SessionKindChat, "claude-haiku-fake", overridden},
		{"a chat on claude ignores a released override with no kind", `[{"harness":"claude","model":"claude-haiku-fake","tier":"deep"}]`, "claude", protocol.SessionKindChat, "claude-haiku-fake", shipped(protocol.ModelTierLight)},
		{"a terminal on claude reads a released override with no kind", `[{"harness":"claude","model":"claude-haiku-fake","tier":"deep"}]`, "claude", protocol.SessionKindTerminal, "claude-haiku-fake", overridden},
		{"a terminal on claude ignores a chat adapter's override", `[{"harness":"claude","kind":"chat","model":"claude-haiku-fake","tier":"deep"}]`, "claude", protocol.SessionKindTerminal, "claude-haiku-fake", shipped(protocol.ModelTierLight)},
		{"a chat on codex reads its chat adapter's override of a model both adapters list", `[{"harness":"codex","kind":"chat","model":"gpt-6-luna","tier":"deep"}]`, "codex", protocol.SessionKindChat, "gpt-6-luna", overridden},
		{"a terminal on codex ignores the chat adapter's override of that model", `[{"harness":"codex","kind":"chat","model":"gpt-6-luna","tier":"deep"}]`, "codex", protocol.SessionKindTerminal, "gpt-6-luna", shipped(protocol.ModelTierLight)},
		{"a chat on codex ignores the terminal's override of that model", `[{"harness":"codex","model":"gpt-6-luna","tier":"deep"}]`, "codex", protocol.SessionKindChat, "gpt-6-luna", shipped(protocol.ModelTierLight)},
		{"a terminal on codex reads its override written with its kind", `[{"harness":"codex","kind":"terminal","model":"gpt-6-luna","tier":"deep"}]`, "codex", protocol.SessionKindTerminal, "gpt-6-luna", overridden},
	} {
		setSetting(t, app, "model_tier_overrides", row.overrides)
		if got := tierOf(row.harness, row.kind, row.model); got != row.want {
			t.Errorf("%s: %s %s %s = %+v, want %+v", row.name, row.harness, row.kind, row.model, got, row.want)
		}
	}

	setSetting(t, app, "model_tier_overrides", `[{"harness":"codex","kind":"chat","model":"gpt-6-luna","tier":"deep"},{"harness":"codex","model":"gpt-6-luna","tier":"standard"}]`)
	chat, terminal := harnessCatalog(app, "codex", protocol.SessionKindChat, false), harnessCatalog(app, "codex", protocol.SessionKindTerminal, false)
	resolved := func(d protocol.TierDefaults) string {
		return fmt.Sprintf("light %s, standard %s, deep %s", protocol.Deref(d.Light), protocol.Deref(d.Standard), protocol.Deref(d.Deep))
	}
	if protocol.Deref(chat.TierDefaults.Light) != "gpt-5.6-luna" || protocol.Deref(chat.TierDefaults.Deep) != "gpt-6.2-sol" {
		t.Errorf("a chat route on codex resolves %s, want light from gpt-5.6-luna, since its own override moved gpt-6-luna to deep after gpt-6.2-sol", resolved(chat.TierDefaults))
	}
	if protocol.Deref(terminal.TierDefaults.Light) != "gpt-5.6-luna" || protocol.Deref(terminal.TierDefaults.Standard) != "gpt-6.1-terra" {
		t.Errorf("a terminal route on codex resolves %s, want light from gpt-5.6-luna and standard from gpt-6.1-terra, ahead of gpt-6-luna", resolved(terminal.TierDefaults))
	}
	if refused := trySetSetting(app, "model_tier_overrides", `[{"harness":"codex","kind":"cloud","model":"gpt-6-luna","tier":"deep"}]`); protocol.Deref(refused.Success) || refused.Error == nil {
		t.Errorf("an override of an unknown kind was accepted: %+v", refused)
	}
	if refused := trySetSetting(app, "model_tier_overrides", `[{"harness":"codex","model":"gpt-6-luna","tier":"deep"},{"harness":"codex","kind":"terminal","model":"gpt-6-luna","tier":"light"}]`); protocol.Deref(refused.Success) || refused.Error == nil {
		t.Errorf("two overrides of one terminal model were accepted: %+v", refused)
	}
}
