package script

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"slices"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/catalog"
)

func TestMain(m *testing.M) {
	if len(os.Args) >= 2 && os.Args[1] == Command {
		if err := Serve(os.Stdin, os.Stdout); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		exitChild()
	}
	os.Exit(m.Run())
}

// exitChild skips the second that os.Exit sleeps in a program built with the race detector. Run waits for each of the
// corpus's 157 children to end, which took 60 s with that sleep.
func exitChild() { syscall.Exit(0) }

func searchIndexHandler(t *testing.T, idx *catalog.SearchIndex) func(json.RawMessage) Answer {
	t.Helper()
	return func(raw json.RawMessage) Answer {
		var opts catalog.SearchOptions
		if err := json.Unmarshal(raw, &opts); err != nil {
			return Answer{Refusal: &Refusal{Code: "usage", Message: err.Error(), Command: "search"}}
		}
		encoded, err := json.Marshal(idx.Search(opts))
		if err != nil {
			t.Fatal(err)
		}
		return Answer{JSON: string(encoded)}
	}
}

func TestSearchGlobalRunsInQuickJSAndKeepsGlobalKeysClean(t *testing.T) {
	t.Parallel()
	idx := catalog.NewSearchIndex([]catalog.SearchDoc{
		{Name: "seed_wait", Family: "seed", Effect: catalog.EffectAct, Signature: "seed_wait({seed})", Summary: "wait on a seed"},
		{Name: "seed_check_add", Family: "seed", Effect: catalog.EffectRecord, Signature: "seed_check_add({seed})", Summary: "add a check"},
		{Name: "seed_check_report", Family: "seed", Effect: catalog.EffectRecord, Signature: "seed_check_report({seed})", Summary: "report a check"},
		{Name: "seed_check_rm", Family: "seed", Effect: catalog.EffectAct, Signature: "seed_check_rm({seed})", Summary: "remove a check"},
		{Name: "seed_show", Family: "seed", Effect: catalog.EffectRead, Signature: "seed_show({seed})", Summary: "show one seed"},
		{Name: "settings_set", Family: "settings", Effect: catalog.EffectAct, Signature: "settings_set()", Summary: "set a setting"},
		{Name: "settings_get", Family: "settings", Effect: catalog.EffectRead, Signature: "settings_get()", Summary: "get a setting"},
		{Name: "settings_list", Family: "settings", Effect: catalog.EffectRead, Signature: "settings_list()", Summary: "list settings"},
	})
	functions := []string{"seed_wait", "seed_check_add", "seed_check_report", "seed_check_rm", "seed_show", "settings_set", "settings_get", "settings_list"}

	out := Run(context.Background(), Job{
		Source: `
const byString = search("seed wait");
const byOpts = search({query: "check", family: "seed", limit: 3});
const browse = search({family: "settings"});
const keys = Object.keys(globalThis);
return {
	firstString: byString.items[0].name,
	firstOpts: byOpts.items[0].name,
	optsLen: byOpts.items.length,
	browseNames: browse.items.map(i => i.name),
	hasSearch: "search" in globalThis && typeof search === "function",
	enumerable: keys.includes("search"),
};`,
		Functions: functions,
		Limits:    DefaultLimits,
		Search:    searchIndexHandler(t, idx),
	}, func(name string, args json.RawMessage) Answer {
		return Answer{JSON: "{}"}
	})
	if out.Failed != "" {
		t.Fatalf("script failed: %s", out.Failed)
	}
	var got struct {
		FirstString string   `json:"firstString"`
		FirstOpts   string   `json:"firstOpts"`
		OptsLen     int      `json:"optsLen"`
		BrowseNames []string `json:"browseNames"`
		HasSearch   bool     `json:"hasSearch"`
		Enumerable  bool     `json:"enumerable"`
	}
	if err := json.Unmarshal([]byte(out.Returned), &got); err != nil {
		t.Fatalf("unmarshal %q: %v", out.Returned, err)
	}
	if got.FirstString != "seed_wait" {
		t.Errorf("search(\"seed wait\") first = %q, want seed_wait", got.FirstString)
	}
	if !strings.HasPrefix(got.FirstOpts, "seed_check") || got.OptsLen != 3 {
		t.Errorf("scoped search returned first=%q len=%d, want seed_check* and len 3", got.FirstOpts, got.OptsLen)
	}
	if !slices.Equal(got.BrowseNames, []string{"settings_get", "settings_list", "settings_set"}) {
		t.Errorf("settings browse = %v, want sorted settings tools", got.BrowseNames)
	}
	if !got.HasSearch || got.Enumerable {
		t.Errorf("hasSearch=%v enumerable=%v, want true and false", got.HasSearch, got.Enumerable)
	}
}

func TestSearchEnforcesInputValidationLimitsAndRefusesMissingHandler(t *testing.T) {
	t.Parallel()
	t.Run("invalid inputs", func(t *testing.T) {
		t.Parallel()
		out := Run(context.Background(), Job{
			Source: `
const errors = [];
for (const call of [
	() => search(123),
	() => search(null),
	() => search(["seed"]),
	() => search("a", "b"),
	() => search({toJSON() {}}),
	() => search({toJSON() { return null }}),
	() => search(new Date(0)),
]) {
	try { call(); errors.push("ok") } catch (e) { errors.push(e.name) }
}
return errors;`,
			Functions: []string{"seed_show"},
			Limits:    DefaultLimits,
			Search:    func(json.RawMessage) Answer { return Answer{JSON: `{"items":[],"total":0,"remaining":0,"next":null}`} },
		}, nil)
		if out.Failed != "" {
			t.Fatalf("script failed: %s", out.Failed)
		}
		var got []string
		if err := json.Unmarshal([]byte(out.Returned), &got); err != nil {
			t.Fatalf("unmarshal %q: %v", out.Returned, err)
		}
		want := []string{"TypeError", "TypeError", "TypeError", "TypeError", "TypeError", "Refusal", "Refusal"}
		if !slices.Equal(got, want) {
			t.Errorf("invalid search calls gave %v, want %v", got, want)
		}
	})

	t.Run("missing handler", func(t *testing.T) {
		t.Parallel()
		noHandler := Run(context.Background(), Job{
			Source:    `search("seed")`,
			Functions: []string{"seed_show"},
			Limits:    DefaultLimits,
		}, nil)
		if !strings.Contains(noHandler.Failed, "no_such_command") {
			t.Errorf("search without handler failed with %q, want no_such_command", noHandler.Failed)
		}
	})

	t.Run("argument size limit", func(t *testing.T) {
		t.Parallel()
		oversized := Run(context.Background(), Job{
			Source:    `search("x".repeat(20 << 20))`,
			Functions: []string{"seed_show"},
			Limits:    DefaultLimits,
			Search:    func(json.RawMessage) Answer { return Answer{JSON: "{}"} },
		}, nil)
		if !strings.Contains(oversized.Failed, "limit of 8 MB of arguments to commands") {
			t.Errorf("oversized search failed with %q, want 8 MB arguments limit", oversized.Failed)
		}
	})

	t.Run("stolen host function", func(t *testing.T) {
		t.Parallel()
		stolen := Run(context.Background(), Job{
			Source: `
let host;
Error.prepareStackTrace = (e, sites) => { host = sites[0].getFunction(); return '' };
try { search({toJSON() {}}) } catch (e) { e.stack }
const results = [];
try { host() } catch (e) { results.push(e.name) }
results.push(JSON.parse(host("7")).refusal.code);
results.push(JSON.parse(host("null")).refusal.code);
return results;`,
			Functions: []string{"seed_show"},
			Limits:    DefaultLimits,
			Search:    func(json.RawMessage) Answer { return Answer{JSON: "{}"} },
		}, nil)
		if stolen.Failed != "" {
			t.Fatalf("stolen searchHost script failed: %s", stolen.Failed)
		}
		var stolenGot []string
		if err := json.Unmarshal([]byte(stolen.Returned), &stolenGot); err != nil {
			t.Fatalf("unmarshal %q: %v", stolen.Returned, err)
		}
		if !slices.Equal(stolenGot, []string{"TypeError", "usage", "usage"}) {
			t.Errorf("stolen searchHost calls gave %v, want [TypeError usage usage]", stolenGot)
		}
	})
}

func TestReferenceErrorSuggestsCloseMatchesUsingBM25(t *testing.T) {
	t.Parallel()
	c, err := catalog.Builtin()
	if err != nil {
		t.Fatal(err)
	}
	var functions []string
	for i := range c.Commands {
		if c.Commands[i].IsTool() {
			functions = append(functions, c.Commands[i].ToolName())
		}
	}

	for _, tc := range []struct {
		call       string
		wantSubstr string
		wantNoNear bool
	}{
		{"seedNotes({})", "seed_note", false},
		{"term_open({})", "terminal_open", false},
		{"harvest_seed({})", "seed_harvest", false},
		{"seed_harv({})", "seed_harvest", false},
		{"seed_nots({})", "seed_notes", false},
		{"zzzz_unrelated_fn({})", "", true},
	} {
		t.Run(tc.call, func(t *testing.T) {
			t.Parallel()
			out := Run(context.Background(), Job{
				Source:    tc.call,
				Functions: functions,
				Limits:    DefaultLimits,
			}, nil)
			if !strings.Contains(out.Failed, "ReferenceError at line 1:") {
				t.Fatalf("%s failed with %q, want ReferenceError at line 1", tc.call, out.Failed)
			}
			if tc.wantNoNear {
				if strings.Contains(out.Failed, "near it:") {
					t.Errorf("%s failed with %q, want no suggestion", tc.call, out.Failed)
				}
				return
			}
			if !strings.Contains(out.Failed, "near it:") || !strings.Contains(out.Failed, tc.wantSubstr) {
				t.Errorf("%s failed with %q, want suggestion containing %q", tc.call, out.Failed, tc.wantSubstr)
			}
		})
	}
}
