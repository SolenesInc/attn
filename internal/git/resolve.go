package git

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

func (c *Client) ResolveRepoDir(ctx context.Context, repoDir string) (string, error) {
	expanded := ExpandPath(repoDir)
	if c.isGitRepo(ctx, expanded) {
		return expanded, nil
	}

	parent := filepath.Dir(expanded)
	base := filepath.Base(expanded)
	if parent == expanded || base == "" {
		return "", fmt.Errorf("repo path not found: %s", expanded)
	}

	entries, err := os.ReadDir(parent)
	if err != nil {
		return "", fmt.Errorf("repo path not found: %s: %w", expanded, err)
	}

	var originMatches []string
	var noOriginMatches []string
	var originMismatches []string
	for _, entry := range entries {
		if !entry.IsDir() {
			continue
		}
		candidate := filepath.Join(parent, entry.Name(), base)
		if !c.isGitRepo(ctx, candidate) {
			continue
		}
		originName := c.originRepoName(ctx, candidate)
		switch {
		case originName == base:
			originMatches = append(originMatches, candidate)
		case originName == "":
			noOriginMatches = append(noOriginMatches, candidate)
		default:
			originMismatches = append(originMismatches, candidate)
		}
	}

	switch len(originMatches) {
	case 1:
		return originMatches[0], nil
	case 0:
		switch len(noOriginMatches) {
		case 1:
			return noOriginMatches[0], nil
		case 0:
			if len(originMismatches) > 0 {
				return "", fmt.Errorf("repo path not found: %s (origin mismatch: %s)", expanded, strings.Join(originMismatches, ", "))
			}
			return "", fmt.Errorf("repo path not found: %s", expanded)
		default:
			return "", fmt.Errorf("repo path not found: %s (multiple matches without origin: %s)", expanded, strings.Join(noOriginMatches, ", "))
		}
	default:
		return "", fmt.Errorf("repo path not found: %s (multiple matches: %s)", expanded, strings.Join(originMatches, ", "))
	}
}

func (c *Client) originRepoName(ctx context.Context, path string) string {
	remote, err := c.configuredOriginURL(ctx, path)
	if err != nil {
		return ""
	}
	return repoNameFromRemote(remote)
}

func (c *Client) OriginIdentity(ctx context.Context, path string) (Identity, error) {
	remote, err := c.configuredOriginURL(ctx, path)
	if err != nil {
		return Identity{}, err
	}
	id, _ := ParseRemote(remote)
	return id, nil
}

func (c *Client) configuredOriginURL(ctx context.Context, path string) (string, error) {
	out, err := c.Output(ctx, OpMetadata, path, "config", "--get-all", "remote.origin.url")
	if err != nil {
		return "", err
	}
	fetchURL, _, _ := strings.Cut(strings.TrimSpace(string(out)), "\n")
	return fetchURL, nil
}

func repoNameFromRemote(remote string) string {
	if remote == "" {
		return ""
	}
	remote = strings.TrimSuffix(remote, ".git")
	remote = strings.ReplaceAll(remote, ":", "/")
	parts := strings.Split(remote, "/")
	if len(parts) == 0 {
		return ""
	}
	return parts[len(parts)-1]
}

func (c *Client) hasRemoteFor(ctx context.Context, dir, cloneURL string) bool {
	out, _ := c.Output(ctx, OpMetadata, dir, "config", "--get-regexp", `^remote\..*\.url$`)
	for _, line := range strings.Split(strings.TrimSpace(string(out)), "\n") {
		if _, url, ok := strings.Cut(line, " "); ok && sameRepository(url, cloneURL) {
			return true
		}
	}
	return false
}

func sameRepository(a, b string) bool {
	idA, hostedA := ParseRemote(a)
	idB, hostedB := ParseRemote(b)
	if hostedA || hostedB {
		return idA == idB
	}
	local := func(path string) string { return strings.TrimSuffix(strings.TrimRight(path, "/"), ".git") }
	return local(a) == local(b)
}
