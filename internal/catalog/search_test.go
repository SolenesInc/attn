package catalog

import (
	"fmt"
	"slices"
	"strings"
	"testing"
)

func TestSearchFieldWeightsRankNameOverFamilyOverDescriptionOverArgs(t *testing.T) {
	idx := NewSearchIndex([]SearchDoc{
		{
			Name:        "delta_run",
			Family:      "delta",
			Effect:      EffectRead,
			Signature:   "delta_run({beacon})",
			Summary:     "run helper",
			Description: "handles routine work",
			Args:        []SearchArg{{Name: "beacon", Doc: "beacon target"}},
		},
		{
			Name:        "gamma_run",
			Family:      "gamma",
			Effect:      EffectRead,
			Signature:   "gamma_run({item})",
			Summary:     "inspect beacon status",
			Description: "reads routine state",
			Args:        []SearchArg{{Name: "item", Doc: "item id"}},
		},
		{
			Name:        "beacon_run",
			Family:      "beacon",
			Effect:      EffectRead,
			Signature:   "beacon_run({item})",
			Summary:     "run helper",
			Description: "reads routine state",
			Args:        []SearchArg{{Name: "item", Doc: "item id"}},
		},
		{
			Name:        "alpha_beacon",
			Family:      "alpha",
			Effect:      EffectRead,
			Signature:   "alpha_beacon({item})",
			Summary:     "run helper",
			Description: "reads routine state",
			Args:        []SearchArg{{Name: "item", Doc: "item id"}},
		},
	})

	for _, query := range []string{"beacon", "beacon routine"} {
		res := idx.Search(SearchOptions{Query: query})
		got := hitNames(res)
		want := []string{"alpha_beacon", "beacon_run", "gamma_run", "delta_run"}
		if !slices.Equal(got, want) {
			t.Errorf("Search(%q) ranked %v, want %v", query, got, want)
		}
	}
}

func TestSearchTokenizationStemmingPrefixAndBrevity(t *testing.T) {
	idx := NewSearchIndex([]SearchDoc{
		{Name: "list_users", Family: "iam", Effect: EffectRead, Summary: "list account users"},
		{Name: "list_user_groups", Family: "iam", Effect: EffectRead, Summary: "list account user groups"},
		{Name: "seed_check_report", Family: "seed", Effect: EffectRecord, Summary: "report proof for a check"},
		{Name: "seed_send_to_chief", Family: "seed", Effect: EffectAct, Summary: "send seed to chief"},
		{Name: "terminal_open", Family: "terminal", Effect: EffectAct, Summary: "open a terminal shell"},
		{Name: "term_info", Family: "term", Effect: EffectRead, Summary: "inspect short term info"},
		{Name: "delegate_status", Family: "delegate", Effect: EffectRead, Summary: "check delegation status"},
		{Name: "pr_watch", Family: "pr", Effect: EffectAct, Summary: "watch a pull request", Args: []SearchArg{{Name: "url", Doc: "pull request address"}}},
		{Name: "seed_search", Family: "seed", Effect: EffectRead, Summary: "search seeds", Args: []SearchArg{{Name: "query", Doc: "search query text"}}},
		{Name: "settings_list", Family: "settings", Effect: EffectRead, Summary: "list settings"},
		{Name: "cronJobRun", Family: "schedule", Effect: EffectAct, Summary: "run a cron job"},
		{Name: "getPRStatus", Family: "pr", Effect: EffectRead, Summary: "read pull request status"},
	})

	for _, tc := range []struct {
		name      string
		query     string
		wantFirst string
		wantHas   []string
		wantNo    []string
	}{
		{
			name:      "brevity prefers shorter name",
			query:     "users",
			wantFirst: "list_users",
			wantHas:   []string{"list_users", "list_user_groups"},
		},
		{
			name:      "camelCase query splits to match snake_case command",
			query:     "seedCheckReport",
			wantFirst: "seed_check_report",
		},
		{
			name:      "kebab-case query matches snake_case command",
			query:     "send-to-chief",
			wantFirst: "seed_send_to_chief",
		},
		{
			name:      "punctuation and whitespace are ignored as separators",
			query:     "  seed / check, (report)! ",
			wantFirst: "seed_check_report",
		},
		{
			name:    "plural -es stemming matches status",
			query:   "statuses",
			wantHas: []string{"delegate_status", "getPRStatus"},
		},
		{
			name:      "plural -es stemming matches watch",
			query:     "watches",
			wantFirst: "pr_watch",
		},
		{
			name:      "plural -ies stemming matches query in args",
			query:     "queries",
			wantFirst: "seed_search",
		},
		{
			name:      "plural -s stemming matches setting",
			query:     "setting",
			wantFirst: "settings_list",
		},
		{
			name:      "camelCase indexed name matches split words and whole word",
			query:     "cronjob",
			wantFirst: "cronJobRun",
		},
		{
			name:      "acronym camelCase splits cleanly",
			query:     "pr status",
			wantFirst: "getPRStatus",
		},
		{
			name:      "4-char prefix matches terminal while exact term ranks first",
			query:     "term",
			wantFirst: "term_info",
			wantHas:   []string{"term_info", "terminal_open"},
		},
		{
			name:   "3-char prefix does not trigger prefix matching",
			query:  "ter",
			wantNo: []string{"terminal_open", "term_info"},
		},
		{
			name:      "4-char prefix with second term matches terminal_open",
			query:     "term open",
			wantFirst: "terminal_open",
		},
		{
			name:   "garbage query returns no hits",
			query:  "zzzzqqqqxxxx",
			wantNo: []string{"list_users", "terminal_open"},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			res := idx.Search(SearchOptions{Query: tc.query})
			got := hitNames(res)
			if tc.wantFirst != "" && (len(got) == 0 || got[0] != tc.wantFirst) {
				t.Errorf("Search(%q) = %v, want first %q", tc.query, got, tc.wantFirst)
			}
			for _, want := range tc.wantHas {
				if !slices.Contains(got, want) {
					t.Errorf("Search(%q) = %v, want it to contain %q", tc.query, got, want)
				}
			}
			for _, absent := range tc.wantNo {
				if slices.Contains(got, absent) {
					t.Errorf("Search(%q) = %v, want it to exclude %q", tc.query, got, absent)
				}
			}
		})
	}
}

func TestSearchFamilyFilteringPaginationAndEmptyBrowse(t *testing.T) {
	seedNames := []string{
		"seed_check_add",
		"seed_check_confirm",
		"seed_check_reject",
		"seed_check_report",
		"seed_check_rm",
	}
	for i := range MaxSearchLimit {
		seedNames = append(seedNames, fmt.Sprintf("seed_item_%02d", i))
	}
	seedCount := len(seedNames)
	docs := make([]SearchDoc, 0, seedCount+3)
	for _, name := range seedNames {
		docs = append(docs, SearchDoc{
			Name:      name,
			Family:    "seed",
			Effect:    EffectRead,
			Signature: name + "()",
			Summary:   "seed command " + name,
		})
	}
	docs = append(docs,
		SearchDoc{Name: "agent_close", Family: "agent", Effect: EffectAct, Signature: "agent_close()", Summary: "close a live session"},
		SearchDoc{Name: "agent_list", Family: "agent", Effect: EffectRead, Signature: "agent_list()", Summary: "list sessions"},
		SearchDoc{Name: "ask_close", Family: "ask", Effect: EffectAct, Signature: "ask_close()", Summary: "close an open ask"},
	)
	idx := NewSearchIndex(docs)

	firstPage := idx.Search(SearchOptions{Family: "seed"})
	if firstPage.Total != seedCount || len(firstPage.Items) != DefaultSearchLimit || firstPage.Remaining != seedCount-DefaultSearchLimit {
		t.Fatalf("empty-query seed browse gave total=%d items=%d remaining=%d, want total=%d items=%d remaining=%d",
			firstPage.Total, len(firstPage.Items), firstPage.Remaining, seedCount, DefaultSearchLimit, seedCount-DefaultSearchLimit)
	}
	if firstPage.Next == nil || firstPage.Next.Offset != DefaultSearchLimit {
		t.Fatalf("next = %+v, want offset %d", firstPage.Next, DefaultSearchLimit)
	}
	if !slices.IsSorted(hitNames(firstPage)) {
		t.Errorf("empty-query browse is not alphabetically sorted: %v", hitNames(firstPage))
	}

	capped := idx.Search(SearchOptions{Family: "seed", Limit: 100})
	if len(capped.Items) != MaxSearchLimit {
		t.Errorf("limit 100 returned %d items, want capped at %d", len(capped.Items), MaxSearchLimit)
	}

	var walked []string
	offset := 0
	for {
		page := idx.Search(SearchOptions{Family: "seed", Limit: 7, Offset: offset})
		for _, item := range page.Items {
			if item.Family != "seed" {
				t.Errorf("seed browse returned item from family %q: %+v", item.Family, item)
			}
			walked = append(walked, item.Name)
		}
		if page.Next == nil {
			if page.Remaining != 0 {
				t.Errorf("last page has remaining=%d with nil next", page.Remaining)
			}
			break
		}
		offset = page.Next.Offset
	}
	if len(walked) != seedCount || !slices.IsSorted(walked) {
		t.Errorf("paginated browse walked %d items (sorted=%v), want %d sorted items", len(walked), slices.IsSorted(walked), seedCount)
	}

	pastEnd := idx.Search(SearchOptions{Family: "seed", Offset: seedCount + 5})
	if pastEnd.Items == nil || len(pastEnd.Items) != 0 || pastEnd.Total != seedCount || pastEnd.Remaining != 0 || pastEnd.Next != nil {
		t.Errorf("past-end offset returned %+v, want empty non-nil items with total=%d", pastEnd, seedCount)
	}

	subFamily := idx.Search(SearchOptions{Family: "seed check", Limit: 25})
	if subFamily.Total != 5 {
		t.Fatalf("sub-family 'seed check' matched %d items, want 5", subFamily.Total)
	}
	for _, item := range subFamily.Items {
		if !strings.HasPrefix(item.Name, "seed_check_") {
			t.Errorf("sub-family 'seed check' included %q", item.Name)
		}
	}

	scoped := idx.Search(SearchOptions{Query: "close", Family: "agent"})
	if len(scoped.Items) == 0 || scoped.Items[0].Name != "agent_close" {
		t.Errorf("scoped close in agent returned %v, want agent_close first", hitNames(scoped))
	}
	for _, item := range scoped.Items {
		if item.Family != "agent" {
			t.Errorf("scoped query leaked family %q (%s)", item.Family, item.Name)
		}
	}

	unknownFamily := idx.Search(SearchOptions{Family: "no_such_family"})
	if unknownFamily.Items == nil || len(unknownFamily.Items) != 0 || unknownFamily.Total != 0 || unknownFamily.Next != nil {
		t.Errorf("unknown family returned %+v, want empty result", unknownFamily)
	}
}

func TestNearestNamesSuggestions(t *testing.T) {
	c, err := Builtin()
	if err != nil {
		t.Fatal(err)
	}
	var allNames []string
	for i := range c.Commands {
		if c.Commands[i].IsTool() {
			allNames = append(allNames, c.Commands[i].ToolName())
		}
	}

	for _, tc := range []struct {
		name      string
		query     string
		pool      []string
		wantFirst string
		wantHas   []string
		wantEmpty bool
	}{
		{
			name:    "typo seed_nots finds seed_notes and seed_note",
			query:   "seed_nots",
			pool:    allNames,
			wantHas: []string{"seed_notes", "seed_note"},
		},
		{
			name:    "camelCase seedNotes finds seed_note",
			query:   "seedNotes",
			pool:    allNames,
			wantHas: []string{"seed_note", "seed_notes"},
		},
		{
			name:      "4-char prefix term_open finds terminal_open",
			query:     "term_open",
			pool:      allNames,
			wantFirst: "terminal_open",
		},
		{
			name:      "swapped words harvest_seed finds seed_harvest",
			query:     "harvest_seed",
			pool:      allNames,
			wantFirst: "seed_harvest",
		},
		{
			name:      "plural seed_waits finds seed_wait",
			query:     "seed_waits",
			pool:      allNames,
			wantFirst: "seed_wait",
		},
		{
			name:      "subcommand 4-char prefix seed_harv finds seed_harvest",
			query:     "seed_harv",
			pool:      allNames,
			wantFirst: "seed_harvest",
		},
		{
			name:      "small pool preserves order on ties",
			query:     "seed_notes",
			pool:      []string{"seed_show", "seed_note", "seed_harvest", "guide"},
			wantFirst: "seed_note",
			wantHas:   []string{"seed_note", "seed_show", "seed_harvest"},
		},
		{
			name:      "unrelated name yields nothing",
			query:     "zzzz_unrelated_xyz",
			pool:      allNames,
			wantEmpty: true,
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got := NearestNames(tc.query, tc.pool, 3)
			if tc.wantEmpty {
				if len(got) != 0 {
					t.Errorf("NearestNames(%q) = %v, want empty", tc.query, got)
				}
				return
			}
			if tc.wantFirst != "" && (len(got) == 0 || got[0] != tc.wantFirst) {
				t.Errorf("NearestNames(%q) = %v, want first %q", tc.query, got, tc.wantFirst)
			}
			for _, want := range tc.wantHas {
				if !slices.Contains(got, want) {
					t.Errorf("NearestNames(%q) = %v, want it to contain %q", tc.query, got, want)
				}
			}
		})
	}
}

func hitNames(res SearchResult) []string {
	out := make([]string, len(res.Items))
	for i, item := range res.Items {
		out[i] = item.Name
	}
	return out
}
