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
