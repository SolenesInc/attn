package store

import (
	"os"
	"testing"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
)

const rustHomeTree = "../../rust/attnd/testdata/home_tree.json"

func TestTheRustDaemonIsGivenTheLayoutGoGivesAFreshHomeDesktop(t *testing.T) {
	want, err := layouttree.EncodeLayout(profiles.HomeTree())
	if err != nil {
		t.Fatal(err)
	}
	if os.Getenv("ATTN_UPDATE_TESTDATA") == "1" {
		if err := os.WriteFile(rustHomeTree, []byte(want), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	got, err := os.ReadFile(rustHomeTree)
	if err != nil {
		t.Fatal(err)
	}
	if string(got) != want {
		t.Fatalf("%s says\n%s\nGo gives a fresh Home desktop\n%s\nrun this test with ATTN_UPDATE_TESTDATA=1", rustHomeTree, got, want)
	}
}
