package claudesdk

import (
	"regexp"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

// TestPortContractMatchesCorpus: each dispatch table of the core holds one row per manifest row of its kind, under
// the family that owns the row, so a family ports a row by filling in its stub and no family edits a table.
func TestPortContractMatchesCorpus(t *testing.T) {
	m, err := corpus.Manifest()
	if err != nil {
		t.Fatal(err)
	}
	files, err := corpus.ClassificationFiles()
	if err != nil {
		t.Fatal(err)
	}
	c := sdkparity.Classify(m, files)
	rows := func(pattern string, keep func(sdkparity.ClassLine) bool) []string {
		re := regexp.MustCompile(pattern)
		var ids []string
		for _, r := range m.Rows {
			if re.MatchString(r.ID) && keep(c.Rows[r.ID]) {
				ids = append(ids, r.ID)
			}
		}
		return ids
	}
	all := func(sdkparity.ClassLine) bool { return true }
	sendable := func(l sdkparity.ClassLine) bool {
		return l.Status != sdkparity.NotPorted && l.Status != sdkparity.NotApplicable
	}
	type tableRow struct{ row, family string }
	check := func(table string, want []string, got []tableRow) {
		t.Helper()
		var ids []string
		for _, r := range got {
			ids = append(ids, r.row)
			if l, ok := c.Rows[r.row]; !ok {
				t.Errorf("%s: %s is not a manifest row", table, r.row)
			} else if l.Family != r.family {
				t.Errorf("%s: %s is under %s, its classification says %s", table, r.row, r.family, l.Family)
			}
		}
		for _, id := range want {
			if !slices.Contains(ids, id) {
				t.Errorf("%s has no row for %s", table, id)
			}
		}
		for _, id := range ids {
			if !slices.Contains(want, id) {
				t.Errorf("%s has %s, which is not a row of its kind", table, id)
			}
		}
	}

	var stdout []tableRow
	for _, r := range stdoutTable {
		stdout = append(stdout, tableRow{r.row, r.family})
		if _, kind, _ := cut(r.row); kind != r.kind {
			t.Errorf("stdoutTable: %s dispatches kind %s", r.row, r.kind)
		}
	}
	check("stdoutTable", rows(`^(wire|capture)\.stdout:`, all), stdout)

	var argv []tableRow
	for _, r := range argvTable {
		for _, id := range r.rows {
			argv = append(argv, tableRow{id, r.family})
		}
	}
	check("argvTable", append(rows(`^capture\.argv:`, sendable), "member:Options.executableArgs", "member:Options.extraArgs"), argv)

	var env []tableRow
	for _, r := range envTable {
		env = append(env, tableRow{r.row, r.family})
	}
	check("envTable", rows(`^capture\.env:`, all), env)

	var init []tableRow
	for _, f := range initializeTable {
		init = append(init, tableRow{f.row, f.family})
	}
	check("initializeTable", rows(`^member:SDKControlInitializeRequest\.[^.]+$`, all), init)

	var methods []tableRow
	for _, r := range methodTable {
		methods = append(methods, tableRow{r.Row, r.Family})
		if r.Row != "member:Query."+r.Method {
			t.Errorf("methodTable: %s is named %s", r.Row, r.Method)
		}
	}
	check("methodTable", rows(`^member:Query\.`, sendable), methods)

	var control []tableRow
	for _, r := range inboundTable {
		control = append(control, tableRow{r.row, r.family})
	}
	for _, r := range outboundTable {
		control = append(control, tableRow{r.row, r.family})
		if _, sub, _ := cut(r.row); sub != r.subtype || r.request.Subtype() != r.subtype {
			t.Errorf("outboundTable: %s sends %s", r.row, r.request.Subtype())
		}
	}
	control = append(control, tableRow{"wire.control_request:initialize", c.Rows["wire.control_request:initialize"].Family})
	check("inboundTable, outboundTable and Begin", rows(`^(wire|capture)\.control_request:`, sendable), control)
}

func cut(id string) (string, string, bool) {
	for i := range id {
		if id[i] == ':' {
			return id[:i], id[i+1:], true
		}
	}
	return id, "", false
}
