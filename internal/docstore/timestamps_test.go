package docstore

import (
	"strings"
	"testing"
	"time"
)

func raggedInstants() []time.Time {
	base := time.Date(2026, 8, 5, 10, 0, 0, 0, time.UTC)
	return []time.Time{
		base,
		base.Add(123400 * time.Microsecond),
		base.Add(123450 * time.Microsecond),
		base.Add(500 * time.Millisecond),
		base.Add(time.Second),
	}
}

func TestEveryStoredStampIsTheSameWidth(t *testing.T) {
	for _, at := range raggedInstants() {
		got := at.Format(TimeFormat)
		if len(got) != 30 {
			t.Fatalf("%q is %d characters, want the same 30 every stamp has", got, len(got))
		}
		if !strings.HasSuffix(got, "Z") {
			t.Fatalf("%q does not end in Z; stamps are stored in UTC", got)
		}
	}
}

func TestATimestampBoundIsReEncodedBeforeItIsCompared(t *testing.T) {
	for _, form := range []string{
		"2026-08-05T10:00:00Z",
		"2026-08-05T10:00:00.000Z",
		"2026-08-05T12:00:00+02:00",
	} {
		c := mustCompile(t, Query{
			Namespace:  "test/approval-gate",
			Collection: "requests",
			Filters:    []Filter{{Field: FieldUpdatedAt, Op: OpGte, Value: form}},
		})
		if len(c.Args) != 1 {
			t.Fatalf("%q compiled to %d arguments, want 1", form, len(c.Args))
		}
		if want := "2026-08-05T10:00:00.000000000Z"; c.Args[0] != want {
			t.Fatalf("%q was bound as %v, want %q", form, c.Args[0], want)
		}
	}
}

func TestATimestampBoundThatIsNotATimestampIsRefused(t *testing.T) {
	_, err := Query{
		Namespace:  "test/approval-gate",
		Collection: "requests",
		Filters:    []Filter{{Field: FieldUpdatedAt, Op: OpGt, Value: "yesterday"}},
	}.Compile(requestsSchema(), nil)
	if err == nil {
		t.Fatal("a filter on updated_at accepted \"yesterday\"")
	}
	if !strings.Contains(err.Error(), "RFC3339") || !strings.Contains(err.Error(), "yesterday") {
		t.Fatalf("error names neither the expected form nor the value given: %v", err)
	}
}

func requestsSchema() CollectionSchema {
	return CollectionSchema{
		Namespace:  "test/approval-gate",
		Collection: "requests",
		Fields: []FieldSpec{
			{Name: "status", Type: FieldString},
			{Name: "attempts", Type: FieldNumber},
			{Name: "urgent", Type: FieldBool},
		},
		Table: "doc_12",
	}
}

func mustCompile(t *testing.T, q Query, anchor ...*Document) Compiled {
	t.Helper()
	var after *Document
	if len(anchor) == 1 {
		after = anchor[0]
	}
	c, err := q.Compile(requestsSchema(), after)
	if err != nil {
		t.Fatalf("compile: %v", err)
	}
	return c
}
