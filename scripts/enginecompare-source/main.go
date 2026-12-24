package main

import (
	"encoding/json"
	"fmt"
	"math/rand"
	"os"
	"os/exec"
	"path/filepath"
	"time"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/store"
)

const usage = `usage: go run ./scripts/enginecompare-source <new file>

Writes a source for internal/enginecompare in the form extract.sh takes out
of a home database: the collections that the garden and the crew declare, with
no documents, so the comparer makes them up, and made-up events.`

const madeUpEvents = 20000

var values = []any{
	nil, true, false, 0, -1, 3.14159, 1e308, 9007199254740993, "", " ", "growing",
	"the quick brown fox jumps over the lazy dog", "<b>bold</b> & \"quoted\" \\ back/slash",
	"line one\nline two\r\n\ttabbed", "Straße İstanbul ΟΔΟΣ", "日本語のテキスト", "👩‍👩‍👧‍👦 🇸🇪 👍🏽",
	"zero\u200bwidth\u2028line", "\u0001\u001f\u007f controls", "s-7k3f9m", "2026-12-23T12:00:00Z",
	[]any{1, []any{2, map[string]any{"a": nil}}}, map[string]any{"nested": map[string]any{"deep": []any{"x", 1.5, true}}},
}

var names = []string{"madeup.seed.changed", "madeup.session.state", "madeup.document.written", "madeup.setting.set", "madeup.tick"}

func main() {
	if len(os.Args) != 2 {
		fmt.Fprintln(os.Stderr, usage)
		os.Exit(2)
	}
	if err := write(os.Args[1]); err != nil {
		fmt.Fprintln(os.Stderr, "enginecompare-source:", err)
		os.Exit(1)
	}
}

func write(out string) error {
	work, err := os.MkdirTemp("", "attn-enginecompare-source-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(work)
	home := filepath.Join(work, "home.db")
	s, err := store.NewWithDB(home)
	if err != nil {
		return err
	}
	start := time.Date(2026, 12, 1, 9, 0, 0, 0, time.UTC)
	for _, schema := range []docstore.CollectionSchema{
		garden.SeedsSchema(), garden.SeedBodiesSchema(), garden.NotesSchema(), garden.BodyVersionsSchema(),
		garden.DispatchesSchema(), garden.BedsSchema(), crew.MembersSchema(),
	} {
		if _, err := s.DefineDocumentCollection(schema, start); err != nil {
			return fmt.Errorf("declare %s/%s: %w", schema.Namespace, schema.Collection, err)
		}
	}
	rng := rand.New(rand.NewSource(1))
	for n := range madeUpEvents {
		payload, err := json.Marshal(map[string]any{"n": n, "value": values[rng.Intn(len(values))], "other": values[rng.Intn(len(values))]})
		if err != nil {
			return err
		}
		e := store.BusEvent{Name: names[rng.Intn(len(names))], Subject: fmt.Sprintf("madeup/%d", rng.Intn(500)), Payload: string(payload), Source: "enginecompare-source"}
		if _, err := s.AppendBusEvent(e, start.Add(time.Duration(n)*1500*time.Millisecond)); err != nil {
			return err
		}
	}
	if err := s.Close(); err != nil {
		return err
	}
	extract := exec.Command("bash", "internal/enginecompare/extract.sh", home, out)
	extract.Stdout, extract.Stderr = os.Stdout, os.Stderr
	return extract.Run()
}
