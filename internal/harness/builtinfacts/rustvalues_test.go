package builtinfacts_test

import (
	"fmt"
	"maps"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtinfacts"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harness/internal/rustvalues"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

func TestTheRustDaemonsHarnessFactsAreGos(t *testing.T) {
	capabilities := []string{"", "ATTN_AGENT_CLAUDE_HOOKS=0", "ATTN_AGENT_CODEX_RESUME=0"}
	facts := map[string]any{}
	for _, set := range capabilities {
		if name, value, ok := strings.Cut(set, "="); ok {
			t.Setenv(name, value)
		}
		for _, id := range append(builtinfacts.IDs(), " CLAUDE ", "Codex", "nobody", "") {
			for _, kind := range harness.Kinds {
				adapter, ok := builtinfacts.Adapter(id, kind)
				facts[fmt.Sprintf("%s|%s|%s", set, id, kind)] = shownFacts(adapter, ok)
			}
			adapter, ok := builtinfacts.NewSessionAdapter(id)
			facts[fmt.Sprintf("%s|%s|new", set, id)] = shownFacts(adapter, ok && builtinfacts.Has(id))
		}
		if name, _, ok := strings.Cut(set, "="); ok {
			t.Setenv(name, "")
		}
	}
	callers := builtinfacts.CallerEnvs()
	slices.SortFunc(callers, func(a, b harness.CallerEnv) int { return strings.Compare(a.Scope, b.Scope) })
	rustvalues.Matches(t, "facts.json", map[string]any{
		"ids": builtinfacts.IDs(), "facts": facts, "callers": fmt.Sprint(callers), "definitions": shownDefinitions(t),
		"compact": compactions(),
	})
}

func words(values ...any) string {
	shown := make([]string, len(values))
	for i, value := range values {
		shown[i] = fmt.Sprintf("%v", value)
	}
	return strings.Join(shown, "|")
}

func shownFacts(f harness.AdapterFacts, ok bool) any {
	if !ok {
		return nil
	}
	tiers := map[string]string{}
	for tier, choice := range f.Tiers {
		tiers[string(tier)] = choice.Model + "/" + choice.Effort
	}
	server := ""
	if f.ServerTerminal != nil {
		server = string(f.ServerTerminal("work"))
	}
	o, s := f.Options, f.Signals
	return map[string]string{
		"options": words(o.Resume, o.Yolo, o.AutoApprove, o.AutoApproveUnreviewed, o.AutomationExecutable, o.InitialPrompt, o.LaunchInstructions, o.ModelPin, o.EffortPin, o.ModelEfforts, o.ContextCap, o.Picker, o.Advisor),
		"signals": words(s.TurnStarts == harness.TurnStartsReported, s.StateAuthority == harness.StateByHarness, s.ReportsTools, s.ReportsBackgroundTasks, s.ReportsSteps, s.ConfirmsFirstTurn, s.StopsReadable, s.StopsClassified, s.ForgetsRecoveredClaim, s.LaunchesWorking),
		"facts":   words(f.Recovery == harness.ByServer, f.ModelDiscovery, f.Activity, f.AgentTools, f.ToolImages, f.ConversationIsSession),
		"texts":   words(f.Executable.Default, f.Executable.Env, f.Executable.Own, f.CrewModel, f.ScrollToBottom, f.Caller.Scope, f.Caller.Conversation, server, string(s.Titles), s.ForkStart),
		"millis":  words(s.Heartbeat.Milliseconds(), s.ReviewerDwell.Milliseconds()),
		"tiers":   fmt.Sprint(tiers),
	}
}

func settings(background string) func(*setting.Setting) string {
	return func(s *setting.Setting) string {
		if s == setting.CodexChatBackgroundCompactionEnabled {
			return background
		}
		return ""
	}
}

func shownDefinitions(t *testing.T) map[string]any {
	shown := map[string]any{}
	tools := &harness.AgentTools{URL: "http://127.0.0.1:1/mcp?a=<b>&c", Credential: "secret"}
	for _, def := range chatdef.Definitions {
		dirs, err := def.Harness.SkillDirs(func(string) string { return "" }, "/home/me")
		if err != nil {
			t.Fatal(err)
		}
		feature := ""
		if def.Feature != nil {
			feature = def.Feature.Key
		}
		terminal := func(at *chatdef.Terminal) any {
			if at == nil {
				return nil
			}
			return []string{fmt.Sprint(at.OfTerminal), at.Beside, strings.Join(at.Args, " ")}
		}
		kinds, picked := map[string]string{}, map[string]string{}
		for _, name := range []string{"review", "$review", "skill:review", "skill", ""} {
			kinds[name] = string(def.CommandKind(name))
		}
		for _, mode := range []protocol.ChatPermissionMode{"", "accept_edits", "auto", "yolo", "never"} {
			picked[string(mode)] = string(def.PermissionMode(mode))
		}
		joined := func(texts []string) string { return strings.Join(texts, " ") }
		modes := map[string]string{}
		for mode, theirs := range def.Modes {
			modes[string(mode)] = theirs
		}
		shown[string(def.ID())] = map[string]any{
			"harness":  words(def.Harness.ID, def.Harness.DisplayName, def.Harness.Logo.Hash(), def.Harness.Provider.ID, def.Harness.Provider.Name, def.Harness.Provider.Logo.Hash(), def.Harness.Owner, joined(dirs), def.ProviderID()),
			"texts":    words(string(def.Protocol), feature, joined(def.Args), def.PiCommand, def.ApprovedPrefix, def.MCPCaller, def.SkillPrefix, joined(def.InstructionsMeta), joined(def.StartupMeta), joined(def.ApprovedTools())),
			"flags":    words(def.ReloadsAtCompaction, def.HTTPTools, def.AttnServerInEnv, def.MapAtLaunch, def.MarksBackground, def.SteersByPrompt, def.StopDropsSteers, def.Models, def.SignInUnconfirmed, def.UpdatesItself, def.Close != nil),
			"efforts":  int(def.Efforts),
			"login":    terminal(def.Login),
			"logout":   terminal(def.Logout),
			"modes":    modes,
			"offered":  def.PermissionModes(),
			"picked":   picked,
			"kinds":    kinds,
			"download": def.Download,
			"env": [][]string{
				append([]string{}, def.ExtraEnv(nil, nil)...), append([]string{}, def.ExtraEnv(settings("true"), nil)...),
				append([]string{}, def.ExtraEnv(settings("off"), tools)...), append([]string{}, def.ExtraEnv(settings("1"), tools)...),
			},
		}
	}
	return shown
}

func compactions() map[string]string {
	windows := []int64{-1, 0, 1, 15_999, 100_000, 106_667, 200_000, 258_400, 272_000, 1_000_000, 1_050_000, 9_223_372_036_854_775_807}
	models := []string{"", "claude-haiku-4-5", "claude-opus-5", "gpt-6.1-sol"}
	at := map[string]string{}
	for id := range maps.Keys(map[string]bool{"claude": true, "codex": true, "agy": true, "opencode": true, "pi": true, "attnx": true, "nobody": true}) {
		for _, model := range models {
			for _, background := range []string{"", "true"} {
				for _, window := range windows {
					key := id + "|" + model + "|" + background
					at[key] += fmt.Sprint(chatdef.CompactThreshold(id, model, window, settings(background)), " ")
				}
			}
		}
	}
	return at
}
