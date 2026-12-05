package git

import (
	"context"
	"encoding/base64"
	"errors"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"strings"
)

var ErrAuthorizationMissing = errors.New("fetching over HTTPS needs an authorization")

func missingHTTPSAuthorization(rawURL, authorization string) bool {
	parsed, err := url.Parse(strings.TrimSpace(rawURL))
	return authorization == "" && err == nil && strings.EqualFold(parsed.Scheme, "https")
}

func RepositoryCacheKey(identity string) string {
	return base64.RawURLEncoding.EncodeToString([]byte(strings.ToLower(strings.TrimSpace(identity))))
}

func (c *Client) ValidateLocalClone(ctx context.Context, path, expectedIdentity string) (string, error) {
	mainRepo, _, err := c.validateLocalClone(ctx, path, expectedIdentity)
	return mainRepo, err
}

func (c *Client) LocalCloneOrigin(ctx context.Context, path, expectedIdentity string) (string, error) {
	_, origin, err := c.validateLocalClone(ctx, path, expectedIdentity)
	return origin, err
}

func (c *Client) validateLocalClone(ctx context.Context, path, expectedIdentity string) (string, string, error) {
	path = CanonicalizePath(path)
	info, err := os.Stat(path)
	if err != nil {
		return "", "", fmt.Errorf("local clone: %w", err)
	}
	if !info.IsDir() {
		return "", "", fmt.Errorf("local clone is not a directory: %s", path)
	}
	root, err := c.GetRepoRoot(ctx, path)
	if err != nil || !sameDirectory(root, path) {
		return "", "", fmt.Errorf("local clone is not a repository root: %s", path)
	}
	mainRepo := c.ResolveMainRepoPath(ctx, root)
	identity, _ := c.OriginIdentity(ctx, mainRepo)
	if identity.String() != strings.ToLower(expectedIdentity) {
		return "", "", fmt.Errorf("local clone origin mismatch: got %s want %s", identity, strings.ToLower(expectedIdentity))
	}
	remoteURL, err := c.configuredOriginURL(ctx, mainRepo)
	if err != nil {
		return "", "", fmt.Errorf("read local clone origin: %w", err)
	}
	if _, err := authorizationForGitURL(remoteURL, "validation"); err != nil {
		return "", "", err
	}
	return mainRepo, remoteURL, nil
}

func authorizationForGitURL(rawURL, authorization string) (string, error) {
	if authorization == "" {
		return "", nil
	}
	if !strings.Contains(rawURL, "://") {
		return "", nil
	}
	parsed, err := url.Parse(strings.TrimSpace(rawURL))
	if err != nil {
		return "", fmt.Errorf("parse git remote URL: %w", err)
	}
	switch strings.ToLower(parsed.Scheme) {
	case "https":
		return authorization, nil
	case "http":
		return "", errors.New("refusing authenticated Git access over plaintext HTTP")
	default:
		return "", nil
	}
}

func (c *Client) EnsureManagedClone(ctx context.Context, cloneURL, target, expectedIdentity, authorization string) (string, bool, error) {
	if _, err := os.Stat(target); err == nil {
		mainRepo, err := c.ValidateLocalClone(ctx, target, expectedIdentity)
		return mainRepo, false, err
	} else if !os.IsNotExist(err) {
		return "", false, fmt.Errorf("inspect managed clone: %w", err)
	}
	if missingHTTPSAuthorization(cloneURL, authorization) {
		return "", false, ErrAuthorizationMissing
	}
	mainRepo, err := c.cloneThroughStaging(ctx, cloneURL, target, expectedIdentity, authorization, c.writePackBitmaps)
	return mainRepo, err == nil, err
}

// ClonePersonal clones into target with the machine's own git credentials. Nothing appears at target unless the
// clone finished and its origin is expectedIdentity.
func (c *Client) ClonePersonal(ctx context.Context, cloneURL, target, expectedIdentity string) (string, error) {
	return c.cloneThroughStaging(ctx, cloneURL, target, expectedIdentity, "", nil)
}

func (c *Client) cloneThroughStaging(ctx context.Context, cloneURL, target, expectedIdentity, authorization string, prepare func(context.Context, string) error) (string, error) {
	parent := filepath.Dir(target)
	if err := os.MkdirAll(parent, 0o700); err != nil {
		return "", fmt.Errorf("create clone parent: %w", err)
	}
	stagingRoot, err := os.MkdirTemp(parent, ".clone-*")
	if err != nil {
		return "", fmt.Errorf("create clone staging directory: %w", err)
	}
	defer os.RemoveAll(stagingRoot)
	staging := filepath.Join(stagingRoot, "repo")
	if err := c.cloneWithHTTPAuthorization(ctx, cloneURL, staging, authorization); err != nil {
		return "", err
	}
	if prepare != nil {
		if err := prepare(ctx, staging); err != nil {
			return "", err
		}
	}
	return c.publishManagedClone(ctx, staging, target, expectedIdentity)
}

func (c *Client) writePackBitmaps(ctx context.Context, repo string) error {
	if out, err := c.Combined(ctx, OpMetadata, repo, "config", "repack.writeBitmaps", "true"); err != nil {
		return fmt.Errorf("enable pack bitmaps: %s", out)
	}
	if out, err := c.Combined(ctx, OpClone, repo, "repack", "-a", "-d", "-b"); err != nil {
		return fmt.Errorf("repack with bitmaps: %s", out)
	}
	return nil
}

func (c *Client) publishManagedClone(ctx context.Context, staging, target, expectedIdentity string) (string, error) {
	if _, err := c.ValidateLocalClone(ctx, staging, expectedIdentity); err != nil {
		return "", err
	}
	if err := os.Rename(staging, target); err != nil {
		return "", fmt.Errorf("publish managed clone: %w", err)
	}
	mainRepo, err := c.ValidateLocalClone(ctx, target, expectedIdentity)
	if err != nil {
		return "", fmt.Errorf("validate published managed clone: %w", err)
	}
	return mainRepo, nil
}
