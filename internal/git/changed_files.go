package git

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// ChangedFile is one entry git status lists in a worktree, with the bytes its working copy holds.
type ChangedFile struct {
	Path   string
	Status string
	Bytes  int64
}

// ChangedWork is every changed and untracked file in a worktree, and Token, which differs as soon as
// any of them, what is staged, or the worktree's HEAD differs.
type ChangedWork struct {
	Files []ChangedFile
	Token string
}

func (w ChangedWork) Bytes() int64 {
	var total int64
	for _, file := range w.Files {
		total += file.Bytes
	}
	return total
}

func (c *Client) ChangedWork(ctx context.Context, path string) (ChangedWork, error) {
	root := CanonicalizePath(path)
	quiet := map[string]string{"GIT_OPTIONAL_LOCKS": "0"}
	status, err := c.outputWithEnv(ctx, OpStatus, root, quiet, nil, "status", "--porcelain", "-z", "--untracked-files=all")
	if err != nil {
		return ChangedWork{}, err
	}
	head, err := c.outputWithEnv(ctx, OpMetadata, root, quiet, nil, "rev-parse", "--verify", "--quiet", "HEAD")
	if err != nil {
		return ChangedWork{}, err
	}
	staged, err := c.outputWithEnv(ctx, OpStatus, root, quiet, nil, "diff", "--cached", "--raw", "-z", "--no-abbrev")
	if err != nil {
		return ChangedWork{}, err
	}
	sum := sha256.New()
	fmt.Fprintf(sum, "%s\x00%s\x00", head, staged)
	var work ChangedWork
	entries := splitNUL(status)
	for i := 0; i < len(entries); i++ {
		entry := entries[i]
		if len(entry) < 4 {
			continue
		}
		file := ChangedFile{Status: entry[:2], Path: entry[3:]}
		if entry[0] == 'R' || entry[0] == 'C' {
			i++
		}
		info, err := os.Lstat(filepath.Join(root, file.Path))
		switch {
		case errors.Is(err, fs.ErrNotExist):
			fmt.Fprintf(sum, "%s\x00%s\x00gone\x00", file.Status, file.Path)
		case err != nil:
			return ChangedWork{}, err
		default:
			if info.Mode().IsRegular() {
				file.Bytes = info.Size()
			}
			fmt.Fprintf(sum, "%s\x00%s\x00%d\x00%d\x00%o\x00", file.Status, file.Path, info.Size(), info.ModTime().UnixNano(), info.Mode())
		}
		work.Files = append(work.Files, file)
	}
	slices.SortFunc(work.Files, func(a, b ChangedFile) int { return strings.Compare(a.Path, b.Path) })
	work.Token = hex.EncodeToString(sum.Sum(nil))[:32]
	return work, nil
}
