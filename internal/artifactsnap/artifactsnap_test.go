package artifactsnap_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/artifactsnap"
)

func TestSnapshotFoldsRelativeResourcesInAndNamesWhatItCannot(t *testing.T) {
	dir := t.TempDir()
	files := map[string]string{
		"shot.png":     "PNG",
		"css/site.css": "body{background:url(../bg.gif)} @import 'more.css';",
		"css/more.css": "p{color:red}",
		"bg.gif":       "GIF",
		"app.js":       "if (a </script> b) {}",
		"clip.mp4":     "MP4",
		"wide.png":     "WIDE",
	}
	for name, body := range files {
		path := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	cases := []struct {
		name     string
		html     string
		has      []string
		lacks    []string
		warnings []string
	}{
		{name: "image", html: `<img src="shot.png">`, has: []string{"data:image/png;base64,UE5H"}, warnings: []string{}},
		{name: "srcset", html: `<img srcset="shot.png 1x, wide.png 2x">`, has: []string{"data:image/png;base64,UE5H 1x", "data:image/png;base64,V0lERQ== 2x"}, warnings: []string{}},
		{name: "video", html: `<video src="./clip.mp4" poster="shot.png"></video>`, has: []string{"data:video/mp4;base64,TVA0", "data:image/png;base64,UE5H"}, warnings: []string{}},
		{name: "stylesheet with url and import", html: `<link rel="stylesheet" href="css/site.css">`, has: []string{"<style>", "data:image/gif;base64,R0lG", "p{color:red}"}, lacks: []string{"<link"}, warnings: []string{}},
		{name: "style element", html: `<style>.a{background:url('shot.png')}</style>`, has: []string{"data:image/png;base64,UE5H"}, warnings: []string{}},
		{name: "style attribute", html: `<div style="background:url(shot.png)"></div>`, has: []string{"data:image/png;base64,UE5H"}, warnings: []string{}},
		{name: "script keeps its body inside the element", html: `<script src="app.js" integrity="x"></script>`, has: []string{"if (a <\\/script> b) {}"}, lacks: []string{"src=", "integrity"}, warnings: []string{}},
		{name: "outside addresses stay", html: `<img src="https://example.com/a.png"><a href="#top">top</a>`, has: []string{"https://example.com/a.png"}, warnings: []string{}},
		{name: "link to a sibling file", html: `<a href="./other.html">next</a><a href="./other.html">again</a>`, warnings: []string{"link to ./other.html is dead"}},
		{name: "missing file", html: `<img src="gone.png">`, has: []string{`src="gone.png"`}, warnings: []string{"gone.png is missing, so the artifact shows it broken"}},
		{name: "frame", html: `<iframe src="inner.html"></iframe>`, warnings: []string{"the frame of inner.html is not folded in, so it shows empty"}},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			page := filepath.Join(dir, "page.html")
			if err := os.WriteFile(page, []byte("<!doctype html>"+c.html), 0o600); err != nil {
				t.Fatal(err)
			}
			out, warnings, err := artifactsnap.Snapshot(page)
			if err != nil {
				t.Fatal(err)
			}
			for _, want := range c.has {
				if !strings.Contains(string(out), want) {
					t.Errorf("snapshot lacks %q:\n%s", want, out)
				}
			}
			for _, unwanted := range c.lacks {
				if strings.Contains(string(out), unwanted) {
					t.Errorf("snapshot still holds %q:\n%s", unwanted, out)
				}
			}
			if !slices.Equal(warnings, c.warnings) {
				t.Errorf("warnings = %q, want %q", warnings, c.warnings)
			}
		})
	}
}
