package notebook_test

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/notebook"
)

func TestTheDefaultNotebookLiesInsideATemporaryDataFolderAndBesideAnInstancesOwn(t *testing.T) {
	home, err := os.UserHomeDir()
	if err != nil {
		t.Fatal(err)
	}
	temporary, production, named := t.TempDir(), config.DataDirForInstance(""), config.DataDirForInstance("own-folder")
	for _, c := range []struct {
		name, instance, dataDir, want string
	}{
		{"a temporary data folder", "", temporary, filepath.Join(temporary, "notebook")},
		{"a named instance on a temporary data folder", "own-folder", temporary, filepath.Join(temporary, "notebook")},
		{"production", "", production, filepath.Join(home, "attn-notebook")},
		{"production with a trailing slash", "", production + "/", filepath.Join(home, "attn-notebook")},
		{"a named instance", "own-folder", named, filepath.Join(home, "attn-notebook-own-folder")},
	} {
		t.Run(c.name, func(t *testing.T) {
			t.Setenv("ATTN_HARNESS_DATA_DIR", "")
			t.Setenv("ATTN_INSTANCE", c.instance)
			t.Setenv("ATTN_DATA_DIR", c.dataDir)
			if got, err := notebook.InstanceRoot(); err != nil || got != c.want {
				t.Fatalf("the default Notebook of data folder %q is %q (%v), want %q", c.dataDir, got, err, c.want)
			}
		})
	}
}
