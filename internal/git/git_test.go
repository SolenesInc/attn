package git

import (
	"os"
	"path/filepath"
	"testing"
)

func canonicalFixturePath(t *testing.T, path string) string {
	t.Helper()
	resolved, err := filepath.EvalSymlinks(path)
	if err != nil {
		t.Fatal(err)
	}
	return filepath.Clean(resolved)
}

func TestCanonicalizePathResolvesSymlinkedAncestorsForMissingPaths(t *testing.T) {
	base := canonicalFixturePath(t, t.TempDir())
	real := filepath.Join(base, "real")
	link := filepath.Join(base, "link")
	liveSub := filepath.Join(real, "nested", "wt", "sub")
	if err := os.MkdirAll(liveSub, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(real, link); err != nil {
		t.Fatal(err)
	}

	symlinkedWT := filepath.Join(link, "nested", "wt")
	symlinkedSub := filepath.Join(symlinkedWT, "sub")
	wantWT := filepath.Join(real, "nested", "wt")
	wantSub := filepath.Join(real, "nested", "wt", "sub")

	if got := CanonicalizePath(symlinkedSub); got != wantSub {
		t.Fatalf("live CanonicalizePath(%q) = %q; want %q", symlinkedSub, got, wantSub)
	}

	if err := os.RemoveAll(wantWT); err != nil {
		t.Fatal(err)
	}

	for name, tc := range map[string]struct{ in, want string }{
		"missing leaf":         {symlinkedWT, wantWT},
		"missing deep tail":    {symlinkedSub, wantSub},
		"missing tail with ..": {filepath.Join(symlinkedSub, ".."), wantWT},
	} {
		if got := CanonicalizePath(tc.in); got != tc.want {
			t.Errorf("%s: CanonicalizePath(%q) = %q; want %q", name, tc.in, got, tc.want)
		}
	}

	dangling := filepath.Join(real, "dangling")
	if err := os.Symlink(filepath.Join(real, "nowhere"), dangling); err != nil {
		t.Fatal(err)
	}
	symlinkedDangling := filepath.Join(link, "dangling", "child")
	wantDangling := filepath.Join(real, "dangling", "child")
	if got := CanonicalizePath(symlinkedDangling); got != wantDangling {
		t.Errorf("dangling symlink ancestor: CanonicalizePath(%q) = %q; want %q", symlinkedDangling, got, wantDangling)
	}
}
