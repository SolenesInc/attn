package docstore

import (
	"strings"
	"testing"
	"unicode"

	"pgregory.net/rapid"
)

func TestPhysicalNamesStayPlainIdentifiers(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		id := rapid.Int64Range(1, 1<<53-1).Draw(t, "row_id")
		table := TableName(id)
		if err := ValidateTableName(table); err != nil {
			t.Fatalf("TableName(%d) = %q is not accepted by its own validator: %v", id, table, err)
		}

		nonPositive := rapid.Int64Range(-1<<20, 0).Draw(t, "non_positive_row_id")
		if err := ValidateTableName(TableName(nonPositive)); err == nil {
			t.Fatalf("TableName(%d) = %q was accepted; only a real row id mints a table",
				nonPositive, TableName(nonPositive))
		}

		name := rapid.StringMatching(`[A-Za-z_][A-Za-z0-9_]{0,16}`).Draw(t, "field")
		column := FieldColumn(name)
		if !strings.HasPrefix(column, fieldColumnPrefix) {
			t.Fatalf("FieldColumn(%q) = %q lost its prefix, so it can collide with a column the store owns", name, column)
		}
		for _, r := range column {
			if r != '_' && !unicode.IsLetter(r) && !unicode.IsDigit(r) {
				t.Fatalf("FieldColumn(%q) = %q holds %q, which needs quoting to be an identifier", name, column, r)
			}
		}
		if expr := FieldExpression(name); strings.ContainsAny(expr, "'\"") != strings.Contains(expr, "'$.") {
			t.Fatalf("FieldExpression(%q) = %q carries a quote it did not put there", name, expr)
		}
	})
}
