package prompts

import (
	"io/fs"
	"regexp"
	"strings"
	"testing"
)

var authorNamePattern = regexp.MustCompile(`\bVictor\b`)

func TestProductPromptsDoNotAddressAuthor(t *testing.T) {
	err := fs.WalkDir(content, "content", func(file string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() || !strings.HasSuffix(file, ".md") {
			return err
		}
		data, err := fs.ReadFile(content, file)
		if err != nil {
			return err
		}
		if authorNamePattern.Match(data) {
			t.Errorf("%s addresses the author by name; product prompts address the user", file)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
}
