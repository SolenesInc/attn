package git

import (
	"bytes"
	"cmp"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"slices"
	"strconv"
	"strings"
)

// LostCommit is a commit only a saved generation reaches.
type LostCommit struct {
	Commit  string
	Subject string
}

// SavedLoss is what releasing a saved generation loses for good: the commits no branch, remote or
// tag reaches, and the saved files that differ from the commit it was saved at. Token names exactly
// this loss. Held says the generation's ref still points at it.
type SavedLoss struct {
	Held    bool
	Commits []LostCommit
	Files   []ChangedFile
	Token   string
}

func (l SavedLoss) Bytes() int64 {
	var total int64
	for _, file := range l.Files {
		total += file.Bytes
	}
	return total
}

// SavedCheckoutLoss reads what releasing saved would lose. A generation whose ref is gone or points
// elsewhere loses nothing more.
func (c *Client) SavedCheckoutLoss(ctx context.Context, repoDir string, saved SavedCheckout) (SavedLoss, error) {
	if _, err := os.Stat(repoDir); errors.Is(err, fs.ErrNotExist) {
		return SavedLoss{Held: false, Token: lossToken(saved.Commit, nil, nil)}, nil
	}
	current, err := c.SavedRefCommit(ctx, repoDir, saved.Ref)
	if err != nil {
		return SavedLoss{}, err
	}
	if current != saved.Commit {
		return SavedLoss{Token: lossToken(saved.Commit, nil, nil)}, nil
	}
	gen, err := c.readGeneration(ctx, repoDir, saved.Commit)
	if err != nil {
		return SavedLoss{}, err
	}
	commits, err := c.unreachedCommits(ctx, repoDir, gen.state.Head)
	if err != nil {
		return SavedLoss{}, err
	}
	files, err := c.savedChanges(ctx, repoDir, gen)
	if err != nil {
		return SavedLoss{}, err
	}
	return SavedLoss{Held: true, Commits: commits, Files: files, Token: lossToken(saved.Commit, commits, files)}, nil
}

func (c *Client) unreachedCommits(ctx context.Context, repoDir, head string) ([]LostCommit, error) {
	out, err := c.outputWithEnv(ctx, OpMetadata, repoDir, nil, nil, "log", "--format=%H%x00%s", head, "--not", "--branches", "--remotes", "--tags", "--")
	if err != nil {
		return nil, err
	}
	var commits []LostCommit
	for _, line := range strings.Split(strings.TrimSpace(string(out)), "\n") {
		if commit, subject, ok := strings.Cut(line, "\x00"); ok {
			commits = append(commits, LostCommit{Commit: commit, Subject: subject})
		}
	}
	return commits, nil
}

func (c *Client) savedChanges(ctx context.Context, repoDir string, gen generation) ([]ChangedFile, error) {
	staged, err := c.rawDiff(ctx, repoDir, gen.state.Head, gen.indexTree)
	if err != nil {
		return nil, err
	}
	unstaged, err := c.rawDiff(ctx, repoDir, gen.indexTree, gen.workTree)
	if err != nil {
		return nil, err
	}
	skipped := map[string]bool{}
	for _, path := range gen.state.Skip {
		skipped[path] = true
	}
	type change struct {
		x, y byte
		oid  string
	}
	changes := map[string]*change{}
	at := func(path string) *change {
		if changes[path] == nil {
			changes[path] = &change{x: ' ', y: ' '}
		}
		return changes[path]
	}
	for _, d := range staged {
		at(d.path).x, at(d.path).oid = d.status, d.oid
	}
	for _, d := range unstaged {
		if d.status == 'D' && skipped[d.path] {
			continue
		}
		ch := at(d.path)
		ch.y = d.status
		if strings.Trim(d.oid, "0") != "" {
			ch.oid = d.oid
		}
	}
	type changedEntry struct {
		path   string
		status string
		oid    string
	}
	entries := make([]changedEntry, 0, len(changes)+len(gen.state.Untracked))
	for path, ch := range changes {
		entries = append(entries, changedEntry{path: path, status: string([]byte{ch.x, ch.y}), oid: ch.oid})
	}
	for _, entry := range gen.state.Untracked {
		entries = append(entries, changedEntry{path: entry.Path, status: "??", oid: entry.Oid})
	}
	slices.SortFunc(entries, func(a, b changedEntry) int {
		return cmp.Or(strings.Compare(a.path, b.path), strings.Compare(a.status, b.status))
	})
	oids := make([]string, 0, len(entries))
	for _, entry := range entries {
		oids = append(oids, entry.oid)
	}
	sizes, err := c.blobSizes(ctx, repoDir, oids)
	if err != nil {
		return nil, err
	}
	files := make([]ChangedFile, 0, len(entries))
	for _, entry := range entries {
		files = append(files, ChangedFile{Path: entry.path, Status: entry.status, Bytes: sizes[entry.oid]})
	}
	return files, nil
}

type rawChange struct {
	status byte
	oid    string
	path   string
}

func (c *Client) rawDiff(ctx context.Context, repoDir, from, to string) ([]rawChange, error) {
	out, err := c.outputWithEnv(ctx, OpDiff, repoDir, nil, nil, "diff", "--raw", "-z", "--no-abbrev", "--no-renames", from, to)
	if err != nil {
		return nil, err
	}
	records := splitNUL(out)
	var changes []rawChange
	for i := 0; i+1 < len(records); i += 2 {
		fields := strings.Fields(records[i])
		if len(fields) != 5 || fields[4] == "" {
			return nil, fmt.Errorf("diff --raw record %q", records[i])
		}
		changes = append(changes, rawChange{status: fields[4][0], oid: fields[3], path: records[i+1]})
	}
	return changes, nil
}

func (c *Client) blobSizes(ctx context.Context, repoDir string, oids []string) (map[string]int64, error) {
	sizes := map[string]int64{}
	var asked []string
	for _, oid := range oids {
		if oid != "" && strings.Trim(oid, "0") != "" {
			asked = append(asked, oid)
		}
	}
	if len(asked) == 0 {
		return sizes, nil
	}
	out, err := c.outputWithEnv(ctx, OpDiff, repoDir, noLazyFetch, strings.NewReader(strings.Join(asked, "\n")+"\n"), "cat-file", "--batch-check")
	if err != nil {
		return nil, err
	}
	for _, line := range bytes.Split(bytes.TrimSpace(out), []byte("\n")) {
		fields := strings.Fields(string(line))
		if len(fields) == 3 {
			size, _ := strconv.ParseInt(fields[2], 10, 64)
			sizes[fields[0]] = size
		}
	}
	return sizes, nil
}

func lossToken(commit string, commits []LostCommit, files []ChangedFile) string {
	sum := sha256.New()
	fmt.Fprintf(sum, "%s\x00", commit)
	for _, lost := range commits {
		fmt.Fprintf(sum, "c\x00%s\x00", lost.Commit)
	}
	for _, file := range files {
		fmt.Fprintf(sum, "f\x00%s\x00%s\x00%d\x00", file.Status, file.Path, file.Bytes)
	}
	return hex.EncodeToString(sum.Sum(nil))[:32]
}
