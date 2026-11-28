package views_test

import (
	"bytes"
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/views"
)

func TestTheViewLanguageCorpusHoldsEachViewAttnShipsAsItShips(t *testing.T) {
	for _, name := range profiles.BuiltInViews {
		shipped, ok := views.Shipped(name)
		if !ok {
			t.Fatalf("attn ships no view %s", name)
		}
		corpus, err := os.ReadFile(filepath.Join("..", "viewlang", "testdata", "v1", "views", name+".md"))
		if err != nil {
			t.Fatalf("the corpus has no copy of %s: %v", name, err)
		}
		if !bytes.Equal(corpus, shipped[views.ViewFile]) {
			t.Errorf("internal/viewlang/testdata/v1/views/%s.md differs from internal/views/builtin/%s.md: copy it and run the corpus test with -update", name, name)
		}
	}
}
