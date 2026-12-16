package guide_test

import (
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"
)

var (
	diagramImageLink = regexp.MustCompile(`!\[([^\]]*)\]\(\.\./diagrams/([^)]+\.svg)\)`)
	internalDocLink  = regexp.MustCompile(`\]\((?:\.\./)+internal/[^)]+\)`)
	internalGoPath   = regexp.MustCompile("`internal/[a-zA-Z0-9_./-]+`")
)

func TestEveryDiagramHasBothSourcesAndRenderedOutputs(t *testing.T) {
	entries, err := os.ReadDir("diagrams")
	if err != nil {
		t.Fatal(err)
	}
	stems := map[string]map[string]bool{}
	for _, entry := range entries {
		if entry.IsDir() {
			continue
		}
		name := entry.Name()
		if name == "AGENTS.md" || name == "CLAUDE.md" {
			continue
		}
		ext := filepath.Ext(name)
		stem := strings.TrimSuffix(name, ext)
		if stems[stem] == nil {
			stems[stem] = map[string]bool{}
		}
		stems[stem][ext] = true
	}
	required := []string{".d2", ".svg", ".mmd", ".txt"}
	var names []string
	for stem := range stems {
		names = append(names, stem)
	}
	slices.Sort(names)
	for _, stem := range names {
		for _, ext := range required {
			if !stems[stem][ext] {
				t.Errorf("docs/guide/diagrams/%s is missing %s (every diagram keeps .d2, .svg, .mmd and .txt together)", stem, ext)
			}
		}
	}
}

func TestDiagramImagesHaveAltTextAndTargets(t *testing.T) {
	for _, dir := range []string{"tutorials", "reference"} {
		paths, err := filepath.Glob(filepath.Join(dir, "*.md"))
		if err != nil {
			t.Fatal(err)
		}
		for _, path := range paths {
			data, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			for _, match := range diagramImageLink.FindAllStringSubmatch(string(data), -1) {
				alt, file := strings.TrimSpace(match[1]), match[2]
				if alt == "" {
					t.Errorf("%s embeds ../diagrams/%s with empty alt text", path, file)
				}
				if _, err := os.Stat(filepath.Join("diagrams", file)); err != nil {
					t.Errorf("%s embeds missing ../diagrams/%s", path, file)
				}
			}
		}
	}
}

func TestGuidePagesDoNotLinkInternalDocsOrGoPaths(t *testing.T) {
	for _, dir := range []string{"tutorials", "reference"} {
		paths, err := filepath.Glob(filepath.Join(dir, "*.md"))
		if err != nil {
			t.Fatal(err)
		}
		for _, path := range paths {
			data, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			text := string(data)
			for _, match := range internalDocLink.FindAllString(text, -1) {
				t.Errorf("%s links to maintainer doc %s; user guide pages must stay self-contained", path, match)
			}
			for _, match := range internalGoPath.FindAllString(text, -1) {
				t.Errorf("%s cites internal source path %s; describe the behavior in user terms instead", path, match)
			}
		}
	}
}
