package chat

import (
	"bytes"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"testing"

	"pgregory.net/rapid"
)

func TestTheJournalReaderReadsEveryKindOfLineTheHostWrites(t *testing.T) {
	dir := t.TempDir()
	run := 0
	rapid.Check(t, func(t *rapid.T) {
		run++
		var journal bytes.Buffer
		var want []JournalLine
		for i := range rapid.IntRange(0, 8).Draw(t, "lines") {
			l := JournalLine{
				Kind: rapid.SampledFrom([]JournalKind{JournalStarted, JournalFromAgent, JournalUnterminated, JournalToAgent, JournalExited}).Draw(t, fmt.Sprint("kind", i)),
				At:   rapid.Int64Range(0, 1<<42).Draw(t, fmt.Sprint("at", i)),
			}
			text := rapid.StringMatching(`[a-z{}":, ]{0,12}`).Draw(t, fmt.Sprint("text", i))
			switch l.Kind {
			case JournalStarted:
				l.PID = rapid.IntRange(1, 1<<22).Draw(t, fmt.Sprint("pid", i))
				fmt.Fprintf(&journal, "s %d %d\n", l.At, l.PID)
			case JournalFromAgent, JournalUnterminated:
				l.Text = []byte(text)
				fmt.Fprintf(&journal, "%c %d %s\n", l.Kind, l.At, text)
			case JournalToAgent:
				l.Seq = rapid.Int64Range(1, 1<<20).Draw(t, fmt.Sprint("seq", i))
				l.Text = []byte(text)
				fmt.Fprintf(&journal, "> %d %d %s\n", l.At, l.Seq, text)
			case JournalExited:
				l.Code = rapid.IntRange(-1, 255).Draw(t, fmt.Sprint("code", i))
				fmt.Fprintf(&journal, "x %d %d\n", l.At, l.Code)
			}
			l.End = int64(journal.Len())
			want = append(want, l)
		}
		path := filepath.Join(dir, fmt.Sprint("journal", run))
		if err := os.WriteFile(path, journal.Bytes(), 0o600); err != nil {
			t.Fatal(err)
		}
		got, err := ReadJournal(path, 0, len(want)+1)
		if err != nil {
			t.Fatal(err)
		}
		if !reflect.DeepEqual(got, want) {
			t.Fatalf("read %+v, want %+v", got, want)
		}
	})
}
