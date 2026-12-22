package git

import (
	"context"
	"fmt"
	"path"
	"strings"
)

const RebuildableFile = ".attn/rebuildable"

// Rebuildable holds the path patterns a repository declares as output its own tools make again.
type Rebuildable []string

func parseRebuildable(content string) (Rebuildable, error) {
	var patterns Rebuildable
	for _, line := range strings.Split(content, "\n") {
		line = strings.TrimSpace(line)
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		pattern := strings.Trim(line, "/")
		if _, err := path.Match(pattern, ""); err != nil || pattern == "" || path.Clean(pattern) != pattern || pattern == "." || strings.HasPrefix(pattern, "../") || pattern == ".." {
			return nil, fmt.Errorf("%s: %q is not a path pattern inside the repository", RebuildableFile, line)
		}
		patterns = append(patterns, pattern)
	}
	return patterns, nil
}

func (r Rebuildable) Covers(entry string) bool {
	for at := strings.TrimSuffix(entry, "/"); at != "" && at != "." && at != "/"; at = path.Dir(at) {
		for _, pattern := range r {
			if matched, _ := path.Match(pattern, at); matched {
				return true
			}
		}
	}
	return false
}

func (c *Client) RebuildableAt(ctx context.Context, repoDir, revision string) (Rebuildable, error) {
	listed, err := c.Output(ctx, OpMetadata, repoDir, "ls-tree", "--full-tree", "--name-only", revision, "--", RebuildableFile)
	if err != nil {
		return nil, err
	}
	if strings.TrimSpace(string(listed)) == "" {
		return nil, nil
	}
	content, err := c.Output(ctx, OpMetadata, repoDir, "cat-file", "blob", revision+":"+RebuildableFile)
	if err != nil {
		return nil, err
	}
	return parseRebuildable(string(content))
}
