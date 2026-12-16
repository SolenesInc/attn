package git

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
)

// SavedCheckout names one generation that holds a linked worktree's work:
// its commit's parent is the checkout's HEAD, and its tree keeps the index,
// the tracked working tree, the untracked files and the worktree's own setup
// as separate parts.
type SavedCheckout struct {
	Ref     string
	Commit  string
	Path    string
	GitDir  string
	Branch  string
	Head    string
	Ignored []string
	// Vouched are the ignored entries a plugin's restore makes again, so a removal may drop them too.
	Vouched []Vouched
}

// Refusal reports why a checkout or a saved generation was left as it was.
// No checkout, ref or worktree registration changed.
type Refusal struct{ Reasons []string }

func (r *Refusal) Error() string { return "kept as it was: " + strings.Join(r.Reasons, "; ") }

func refuse(reasons ...string) error { return &Refusal{Reasons: reasons} }

type treeEntry struct {
	Mode, Oid, Path string
	Perm            fs.FileMode
}

type savedState struct {
	Head      string
	Branch    string
	Index     []treeEntry
	Skip      []string
	Work      []treeEntry
	Untracked []treeEntry
	Setup     map[string]string
	EmptyDirs []string
}

type savedManifest struct {
	Version   int                    `json:"version"`
	Head      string                 `json:"head"`
	Branch    string                 `json:"branch,omitempty"`
	Cwd       string                 `json:"cwd,omitempty"`
	Skip      []string               `json:"skip,omitempty"`
	EmptyDirs []string               `json:"empty_dirs,omitempty"`
	FileMode  fs.FileMode            `json:"file_mode"`
	ExecMode  fs.FileMode            `json:"exec_mode"`
	Modes     map[string]fs.FileMode `json:"modes,omitempty"`
}

const manifestVersion = 2

type generation struct {
	state     savedState
	cwd       string
	indexTree string
	workTree  string
}

type liveCheckout struct {
	root, gitDir, commonDir string
	state                   savedState
	ignored                 []string
}

const (
	setupSparse         = "sparse-checkout"
	setupWorktreeConfig = "config.worktree"
	partIndex           = "index"
	partWork            = "worktree"
	partUntracked       = "untracked"
	partManifest        = "manifest.json"
)

var savedCheckoutIdentity = map[string]string{
	"GIT_AUTHOR_NAME":     "attn",
	"GIT_AUTHOR_EMAIL":    "checkout@attn.invalid",
	"GIT_COMMITTER_NAME":  "attn",
	"GIT_COMMITTER_EMAIL": "checkout@attn.invalid",
}

var noLazyFetch = map[string]string{"GIT_NO_LAZY_FETCH": "1"}

var supportedWorktreeConfig = []string{"core.sparsecheckout", "core.sparsecheckoutcone", "index.sparse"}

// SaveCheckout records the linked worktree at path in a new generation at
// ref, which must not exist yet. cwd, relative to path, is kept as an empty
// directory when nothing else would recreate it. Branch and stash refs stay
// unchanged. Work the generation cannot hold exactly comes back as a Refusal.
func (c *Client) SaveCheckout(ctx context.Context, path, ref, cwd string) (SavedCheckout, error) {
	if cwd != "" && !filepath.IsLocal(cwd) {
		return SavedCheckout{}, refuse(fmt.Sprintf("cwd %q is not inside the checkout", cwd))
	}
	live, err := c.readCheckout(ctx, CanonicalizePath(path), cwd, true)
	if err != nil {
		return SavedCheckout{}, err
	}
	commit, err := c.writeGeneration(ctx, live, cwd)
	if err != nil {
		return SavedCheckout{}, err
	}
	if _, err := c.outputWithEnv(ctx, OpMetadata, live.root, nil, nil, "update-ref", ref, commit, ""); err != nil {
		return SavedCheckout{}, refuse(fmt.Sprintf("%s already exists or cannot be created: %v", ref, err))
	}
	if err := c.confirmSaved(ctx, live, commit, cwd); err != nil {
		_, _ = c.outputWithEnv(context.WithoutCancel(ctx), OpMetadata, live.root, nil, nil, "update-ref", "-d", ref, commit)
		return SavedCheckout{}, err
	}
	return SavedCheckout{Ref: ref, Commit: commit, Path: live.root, GitDir: live.gitDir, Branch: live.state.Branch, Head: live.state.Head, Ignored: live.ignored}, nil
}

func (c *Client) confirmSaved(ctx context.Context, live liveCheckout, commit, cwd string) error {
	saved, err := c.readGeneration(ctx, live.root, commit)
	if err != nil {
		return err
	}
	if diff := stateDifference(live.state, saved.state); diff != "" {
		return fmt.Errorf("saved generation %s does not match the checkout: %s", commit, diff)
	}
	again, err := c.readCheckout(ctx, live.root, cwd, false)
	if err != nil {
		return err
	}
	if diff := stateDifference(live.state, again.state); diff != "" {
		return refuse("the checkout changed while saving: " + diff)
	}
	return nil
}

// RemoveSavedCheckout removes the checkout saved, after verifying again that
// the generation holds everything on disk in it and that SortIgnored finds
// every ignored path replaceable. The checkout is first moved aside on the same volume and
// verified there. A checkout that no longer matches comes back to its path
// and is kept. A removal that was interrupted resumes from where it stopped.
func (c *Client) RemoveSavedCheckout(ctx context.Context, saved SavedCheckout) error {
	aside, removed, err := removalPaths(saved)
	if err != nil {
		return err
	}
	if _, err := os.Lstat(saved.Path); errors.Is(err, fs.ErrNotExist) {
		if exists(aside) {
			return c.removeAside(ctx, saved, aside, removed)
		}
		return finishRemoval(saved, removed)
	}
	gen, err := c.savedGeneration(ctx, saved.Path, saved)
	if err != nil {
		return err
	}
	live, err := c.matchingCheckout(ctx, saved.Path, gen, saved.keptIgnored(saved.Path))
	if err != nil {
		return err
	}
	if CanonicalizePath(live.gitDir) != CanonicalizePath(saved.GitDir) {
		return refuse(fmt.Sprintf("%s now uses %s, not %s", saved.Path, live.gitDir, saved.GitDir))
	}
	if err := checkWorktreeRegistration(live.gitDir, live.root); err != nil {
		return refuse(err.Error())
	}
	for _, taken := range []string{aside, removed} {
		if exists(taken) {
			return refuse(taken + " already exists")
		}
	}
	if err := os.Rename(live.root, aside); err != nil {
		return refuse(fmt.Sprintf("move aside: %v", err))
	}
	return c.removeAside(ctx, saved, aside, removed)
}

func removalPaths(saved SavedCheckout) (aside, removed string, err error) {
	if len(saved.Commit) < 12 || saved.Path == "" || saved.GitDir == "" {
		return "", "", fmt.Errorf("saved checkout %+v is incomplete", saved)
	}
	prefix := filepath.Join(filepath.Dir(saved.Path), "."+filepath.Base(saved.Path))
	return prefix + ".attn-removing-" + saved.Commit[:12], prefix + ".attn-removed-" + saved.Commit[:12], nil
}

func exists(path string) bool {
	_, err := os.Lstat(path)
	return !errors.Is(err, fs.ErrNotExist)
}

func (c *Client) removeAside(ctx context.Context, saved SavedCheckout, aside, removed string) error {
	err := c.disposeAside(ctx, saved, aside)
	if err == nil {
		err = os.Rename(aside, removed)
	}
	if err != nil {
		if exists(saved.Path) {
			return fmt.Errorf("%v; the original stays at %s because %s is taken", err, aside, saved.Path)
		}
		if renameErr := os.Rename(aside, saved.Path); renameErr != nil {
			return fmt.Errorf("%v; the original stays at %s: %v", err, aside, renameErr)
		}
		return err
	}
	return finishRemoval(saved, removed)
}

func (c *Client) disposeAside(ctx context.Context, saved SavedCheckout, aside string) error {
	gen, err := c.savedGeneration(ctx, aside, saved)
	if err != nil {
		return err
	}
	live, err := c.matchingCheckout(ctx, aside, gen, saved.keptIgnored(aside))
	if err != nil {
		return err
	}
	if CanonicalizePath(live.gitDir) != CanonicalizePath(saved.GitDir) {
		return refuse(fmt.Sprintf("%s uses %s, not %s", aside, live.gitDir, saved.GitDir))
	}
	if err := checkWorktreeRegistration(live.gitDir, saved.Path); err != nil {
		return refuse(err.Error())
	}
	if len(live.ignored) == 0 {
		return nil
	}
	for _, ignored := range live.ignored {
		if err := os.RemoveAll(filepath.Join(aside, ignored)); err != nil {
			return err
		}
	}
	_, err = c.matchingCheckout(ctx, aside, gen, saved.keptIgnored(aside))
	return err
}

func finishRemoval(saved SavedCheckout, removed string) error {
	if err := os.RemoveAll(removed); err != nil {
		return err
	}
	if checkWorktreeRegistration(saved.GitDir, saved.Path) != nil {
		return nil
	}
	return os.RemoveAll(saved.GitDir)
}

// matchingCheckout reads the checkout at root and refuses it unless it is the generation and kept,
// given its ignored entries, leaves none.
func (c *Client) matchingCheckout(ctx context.Context, root string, gen generation, kept func(ignored []string) []string) (liveCheckout, error) {
	live, err := c.readCheckout(ctx, root, gen.cwd, false)
	if err != nil {
		return liveCheckout{}, err
	}
	if diff := stateDifference(gen.state, live.state); diff != "" {
		return liveCheckout{}, refuse("the checkout changed since saving: " + diff)
	}
	var reasons []string
	for _, ignored := range kept(live.ignored) {
		reasons = append(reasons, "ignored "+ignored+" is not disposable")
	}
	if len(reasons) > 0 {
		return liveCheckout{}, refuse(reasons...)
	}
	return live, nil
}

func checkWorktreeRegistration(gitDir, root string) error {
	content, err := os.ReadFile(filepath.Join(gitDir, "gitdir"))
	if err != nil {
		return err
	}
	registered := strings.TrimSpace(string(content))
	if !filepath.IsAbs(registered) {
		registered = filepath.Join(gitDir, registered)
	}
	if CanonicalizePath(filepath.Dir(registered)) != CanonicalizePath(root) {
		return fmt.Errorf("%s registers %s, not %s", gitDir, registered, root)
	}
	return nil
}

// RestoreSavedCheckout recreates the checkout saved at its path from the
// generation: the branch at the saved tip, the worktree's setup, the index
// and every saved file. The path must be free, no removal of it may be
// half-verified, and the branch must still point at the saved tip; otherwise
// it returns a Refusal and changes nothing. It first finishes a verified
// removal that was interrupted.
// A restore whose files cannot all be written, as on a full disk, is taken
// back out and returns a Refusal. A restore that does not match the
// generation returns an error and leaves the new checkout in place for
// inspection.
func (c *Client) RestoreSavedCheckout(ctx context.Context, repoDir string, saved SavedCheckout) error {
	if _, err := os.Lstat(saved.Path); !errors.Is(err, fs.ErrNotExist) {
		return refuse(saved.Path + " is taken")
	}
	gen, err := c.savedGeneration(ctx, repoDir, saved)
	if err != nil {
		return err
	}
	aside, removed, err := removalPaths(saved)
	if err != nil {
		return err
	}
	if exists(aside) {
		return refuse("an interrupted removal left " + aside + "; remove the saved checkout again to finish it")
	}
	state := gen.state
	add := []string{"worktree", "add", "--no-checkout"}
	if state.Branch != "" {
		tip, err := c.outputWithEnv(ctx, OpMetadata, repoDir, nil, nil, "rev-parse", "--verify", "--quiet", "refs/heads/"+state.Branch)
		if err != nil {
			return refuse("branch " + state.Branch + " no longer exists")
		}
		if moved := strings.TrimSpace(string(tip)); moved != state.Head {
			return refuse(fmt.Sprintf("branch %s moved from %s to %s", state.Branch, state.Head, moved))
		}
		add = append(add, "--", saved.Path, state.Branch)
	} else {
		add = append(add, "--detach", "--", saved.Path, state.Head)
	}
	if _, ok := state.Setup[setupWorktreeConfig]; ok {
		if out, _ := c.Output(ctx, OpMetadata, repoDir, "config", "--bool", "extensions.worktreeConfig"); strings.TrimSpace(string(out)) != "true" {
			return refuse("extensions.worktreeConfig is off, so the saved config.worktree would not apply")
		}
	}
	if exists(removed) || checkWorktreeRegistration(saved.GitDir, saved.Path) == nil {
		if err := finishRemoval(saved, removed); err != nil {
			return err
		}
	}
	if out, err := c.Combined(ctx, OpWorktree, repoDir, add...); err != nil {
		return refuse(fmt.Sprintf("git worktree add: %s", strings.TrimSpace(string(out))))
	}
	if err := c.populateCheckout(ctx, saved.Path, gen); err != nil {
		if undoErr := c.TakeBackRestore(ctx, repoDir, saved.Path); undoErr != nil {
			return fmt.Errorf("restore %s: %w; %w", saved.Path, err, undoErr)
		}
		return refuse(fmt.Sprintf("writing %s failed, so it was taken back out: %v", saved.Path, err))
	}
	restored, err := c.readCheckout(ctx, saved.Path, gen.cwd, false)
	if err != nil {
		return fmt.Errorf("verify restored %s: %w", saved.Path, err)
	}
	if diff := stateDifference(state, restored.state); diff != "" {
		return fmt.Errorf("restored %s does not match the saved generation: %s", saved.Path, diff)
	}
	return nil
}

func (saved SavedCheckout) keptIgnored(root string) func([]string) []string {
	return func(ignored []string) []string { return SortIgnored(root, ignored, saved.Vouched).Kept }
}

// TakeBackRestore removes, with everything in it, a checkout that a restore
// put back at path and did not finish. Only the restore that put it back
// calls this, while its generation still holds everything saved.
func (c *Client) TakeBackRestore(ctx context.Context, repoDir, path string) error {
	if out, err := c.Combined(context.WithoutCancel(ctx), OpWorktree, repoDir, "worktree", "remove", "--force", "--", path); err != nil {
		return fmt.Errorf("taking %s back out failed: %s", path, strings.TrimSpace(string(out)))
	}
	return nil
}

// MatchesSavedCheckout returns nil when the checkout at the saved path is
// the generation put back whole and registered at that path, holding no
// ignored entries unless withIgnored; otherwise a Refusal that names the
// difference.
func (c *Client) MatchesSavedCheckout(ctx context.Context, repoDir string, saved SavedCheckout, withIgnored bool) error {
	tolerated := func(ignored []string) []string {
		if withIgnored {
			return nil
		}
		return ignored
	}
	gen, err := c.savedGeneration(ctx, repoDir, saved)
	if err != nil {
		return err
	}
	live, err := c.matchingCheckout(ctx, saved.Path, gen, tolerated)
	if err != nil {
		return err
	}
	if err := checkWorktreeRegistration(live.gitDir, live.root); err != nil {
		return refuse(err.Error())
	}
	return nil
}

func (c *Client) populateCheckout(ctx context.Context, root string, gen generation) error {
	gitDir, err := c.outputWithEnv(ctx, OpMetadata, root, nil, nil, "rev-parse", "--absolute-git-dir")
	if err != nil {
		return err
	}
	admin := strings.TrimSpace(string(gitDir))
	for _, name := range []string{setupSparse, setupWorktreeConfig} {
		target := filepath.Join(admin, name)
		if name == setupSparse {
			target = filepath.Join(admin, "info", name)
		}
		content, ok := gen.state.Setup[name]
		if !ok {
			if err := os.Remove(target); err != nil && !errors.Is(err, fs.ErrNotExist) {
				return err
			}
			continue
		}
		if err := os.MkdirAll(filepath.Dir(target), 0o777); err != nil {
			return err
		}
		if err := os.WriteFile(target, []byte(content), 0o666); err != nil {
			return err
		}
	}
	if _, err := c.outputWithEnv(ctx, OpWorktree, root, nil, nil, "read-tree", gen.indexTree); err != nil {
		return err
	}
	if len(gen.state.Skip) > 0 {
		paths := strings.NewReader(strings.Join(gen.state.Skip, "\x00") + "\x00")
		if _, err := c.outputWithEnv(ctx, OpWorktree, root, nil, paths, "update-index", "-z", "--skip-worktree", "--stdin"); err != nil {
			return err
		}
	}
	if err := c.writeFiles(ctx, root, append(slices.Clone(gen.state.Work), gen.state.Untracked...)); err != nil {
		return err
	}
	for _, dir := range gen.state.EmptyDirs {
		if err := os.MkdirAll(filepath.Join(root, dir), 0o777); err != nil {
			return err
		}
	}
	enabled := func(key string) bool {
		out, _ := c.outputWithEnv(ctx, OpMetadata, root, nil, nil, "config", "--bool", key)
		return strings.TrimSpace(string(out)) == "true"
	}
	if enabled("core.sparseCheckout") && enabled("index.sparse") {
		if _, err := c.outputWithEnv(ctx, OpWorktree, root, nil, nil, "sparse-checkout", "reapply"); err != nil {
			return err
		}
	}
	_, err = c.outputWithEnv(ctx, OpWorktree, root, nil, nil, "update-index", "-q", "--refresh")
	return err
}

func (c *Client) writeFiles(ctx context.Context, root string, entries []treeEntry) error {
	if len(entries) == 0 {
		return nil
	}
	var stdin bytes.Buffer
	for _, entry := range entries {
		stdin.WriteString(entry.Oid + "\n")
	}
	var writeErr error
	read := func(out io.Reader) bool {
		reader := bufio.NewReader(out)
		for _, entry := range entries {
			if writeErr = writeBlob(reader, root, entry); writeErr != nil {
				return true
			}
		}
		return false
	}
	_, err := launchGit(ctx, OpWorktree, defaultTimeout(OpWorktree), gitProcess{dir: root, stdin: &stdin, read: read}, "cat-file", "--batch")
	if writeErr != nil {
		return writeErr
	}
	return withStderr([]string{"cat-file"}, err)
}

func writeBlob(reader *bufio.Reader, root string, entry treeEntry) error {
	header, err := reader.ReadString('\n')
	if err != nil {
		return fmt.Errorf("read %s: %w", entry.Path, err)
	}
	fields := strings.Fields(header)
	if len(fields) != 3 || fields[1] != "blob" {
		return fmt.Errorf("object %s for %s: %s", entry.Oid, entry.Path, strings.TrimSpace(header))
	}
	size, err := strconv.ParseInt(fields[2], 10, 64)
	if err != nil {
		return fmt.Errorf("object %s: header %q", entry.Oid, header)
	}
	target := filepath.Join(root, entry.Path)
	if err := os.MkdirAll(filepath.Dir(target), 0o777); err != nil {
		return err
	}
	if entry.Mode == "120000" {
		link := make([]byte, size)
		if _, err := io.ReadFull(reader, link); err != nil {
			return err
		}
		if err := os.Symlink(string(link), target); err != nil {
			return err
		}
	} else {
		file, err := os.OpenFile(target, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
		if err != nil {
			return err
		}
		_, copyErr := io.CopyN(file, reader, size)
		if err := errors.Join(copyErr, file.Chmod(entry.Perm), file.Close()); err != nil {
			return err
		}
	}
	_, err = reader.Discard(1)
	return err
}

// SavedRefCommit returns the commit ref points at directly in repoDir, or "" when ref does not exist.
func (c *Client) SavedRefCommit(ctx context.Context, repoDir, ref string) (string, error) {
	out, err := c.outputWithEnv(ctx, OpMetadata, repoDir, nil, nil, "for-each-ref", "--format=%(objectname)", ref)
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(string(out)), nil
}

// ReleaseSavedCheckout deletes the generation's ref when it still points at
// the saved commit. A ref already gone is released.
func (c *Client) ReleaseSavedCheckout(ctx context.Context, repoDir string, saved SavedCheckout) error {
	current, err := c.SavedRefCommit(ctx, repoDir, saved.Ref)
	if err != nil {
		return err
	}
	switch current {
	case "":
		return nil
	case saved.Commit:
		_, err = c.outputWithEnv(ctx, OpMetadata, repoDir, nil, nil, "update-ref", "-d", saved.Ref, saved.Commit)
		return err
	default:
		return refuse(fmt.Sprintf("%s points at %s, not %s", saved.Ref, current, saved.Commit))
	}
}

func (c *Client) savedGeneration(ctx context.Context, repoDir string, saved SavedCheckout) (generation, error) {
	current, err := c.SavedRefCommit(ctx, repoDir, saved.Ref)
	if err != nil {
		return generation{}, err
	}
	if current != saved.Commit {
		return generation{}, refuse(fmt.Sprintf("%s points at %q, not %s", saved.Ref, current, saved.Commit))
	}
	return c.readGeneration(ctx, repoDir, saved.Commit)
}

func (c *Client) readCheckout(ctx context.Context, root, cwd string, write bool) (liveCheckout, error) {
	git := func(args ...string) (string, error) {
		out, err := c.outputWithEnv(ctx, OpMetadata, root, nil, nil, args...)
		return string(out), err
	}
	top, err := git("rev-parse", "--show-toplevel", "--absolute-git-dir", "--path-format=absolute", "--git-common-dir")
	if err != nil {
		return liveCheckout{}, err
	}
	lines := strings.Split(strings.TrimSpace(top), "\n")
	if len(lines) != 3 {
		return liveCheckout{}, fmt.Errorf("rev-parse in %s: %q", root, top)
	}
	live := liveCheckout{root: root, gitDir: lines[1], commonDir: lines[2]}
	if CanonicalizePath(lines[0]) != root {
		return liveCheckout{}, refuse(root + " is not the top of a checkout")
	}
	if CanonicalizePath(live.gitDir) == CanonicalizePath(live.commonDir) {
		return liveCheckout{}, refuse(root + " is a repository's main checkout, not a linked worktree")
	}
	setup, reasons, err := inspectWorktreeGitDir(ctx, c, live.gitDir)
	if err != nil {
		return liveCheckout{}, err
	}
	only, err := c.reflogOnlyCommits(ctx, root, live.gitDir, live.commonDir)
	if err != nil {
		return liveCheckout{}, err
	}
	if only > 0 {
		reasons = append(reasons, fmt.Sprintf("%d commits are reachable only from this worktree's HEAD reflog", only))
	}
	head, err := git("rev-parse", "--verify", "--quiet", "HEAD")
	if err != nil {
		return liveCheckout{}, refuse(root + " has no commit at HEAD")
	}
	branch, _ := git("symbolic-ref", "--quiet", "HEAD")
	if branch = strings.TrimSpace(branch); branch != "" && !strings.HasPrefix(branch, "refs/heads/") {
		reasons = append(reasons, "HEAD points at "+branch+", not a branch")
	}
	sparse, _ := git("config", "--bool", "core.sparseCheckout")
	live.state = savedState{Head: strings.TrimSpace(head), Branch: strings.TrimPrefix(branch, "refs/heads/"), Setup: setup}

	listed, err := git("ls-files", "--stage", "-v", "-z")
	if err != nil {
		return liveCheckout{}, err
	}
	var tracked []string
	for _, record := range splitNUL([]byte(listed)) {
		meta, path, _ := strings.Cut(record, "\t")
		fields := strings.Fields(meta)
		if len(fields) != 4 {
			return liveCheckout{}, fmt.Errorf("ls-files record %q", record)
		}
		tag, mode, oid, stage := fields[0], fields[1], fields[2], fields[3]
		switch {
		case stage != "0":
			reasons = append(reasons, "unresolved conflict in "+path)
			continue
		case mode == "160000":
			reasons = append(reasons, "submodule "+path+" is not supported")
			continue
		case tag == "S" && strings.TrimSpace(sparse) != "true":
			reasons = append(reasons, path+" is marked skip-worktree without a sparse checkout")
		case tag == "S":
			live.state.Skip = append(live.state.Skip, path)
			if _, err := os.Lstat(filepath.Join(root, path)); err == nil {
				reasons = append(reasons, path+" is outside the sparse selection but on disk")
			}
		case tag != "H":
			reasons = append(reasons, fmt.Sprintf("%s carries index flag %q", path, tag))
		default:
			tracked = append(tracked, path)
		}
		live.state.Index = append(live.state.Index, treeEntry{Mode: mode, Oid: oid, Path: path})
	}
	untracked, err := git("ls-files", "--others", "--exclude-standard", "-z")
	if err != nil {
		return liveCheckout{}, err
	}
	var others []string
	for _, path := range splitNUL([]byte(untracked)) {
		if strings.HasSuffix(path, "/") {
			reasons = append(reasons, "nested repository "+path)
			continue
		}
		others = append(others, path)
	}
	ignored, err := git("ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z")
	if err != nil {
		return liveCheckout{}, err
	}
	live.ignored = splitNUL([]byte(ignored))
	work, workReasons, err := c.hashFiles(ctx, root, tracked, write)
	if err != nil {
		return liveCheckout{}, err
	}
	extra, extraReasons, err := c.hashFiles(ctx, root, others, write)
	if err != nil {
		return liveCheckout{}, err
	}
	reasons = append(append(reasons, workReasons...), extraReasons...)
	if len(reasons) == 0 {
		if reasons, err = unsavedOnDisk(root, live.ignored, work, extra); err != nil {
			return liveCheckout{}, err
		}
	}
	if len(reasons) > 0 {
		return liveCheckout{}, refuse(reasons...)
	}
	live.state.Work, live.state.Untracked = work, extra
	if cwd = filepath.ToSlash(filepath.Clean(cwd)); cwd != "." && cwd != "" && needsEmptyDir(root, cwd, work, extra) {
		live.state.EmptyDirs = []string{cwd}
	}
	return live, nil
}

func needsEmptyDir(root, cwd string, entries ...[]treeEntry) bool {
	if info, err := os.Lstat(filepath.Join(root, cwd)); err != nil || !info.IsDir() {
		return false
	}
	for _, list := range entries {
		for _, entry := range list {
			if strings.HasPrefix(entry.Path, cwd+"/") {
				return false
			}
		}
	}
	return true
}

const unsavedReported = 5

func unsavedOnDisk(root string, ignored []string, saved ...[]treeEntry) ([]string, error) {
	accounted := map[string]bool{".git": true}
	for _, path := range ignored {
		accounted[strings.TrimSuffix(path, "/")] = true
	}
	for _, list := range saved {
		for _, entry := range list {
			accounted[entry.Path] = true
		}
	}
	var unsaved []string
	err := filepath.WalkDir(root, func(path string, d fs.DirEntry, err error) error {
		rel, _ := filepath.Rel(root, path)
		rel = filepath.ToSlash(rel)
		switch {
		case err != nil:
			unsaved = append(unsaved, fmt.Sprintf("cannot read %s: %v", rel, err))
			return nil
		case rel == ".":
			return nil
		case accounted[rel] && d.IsDir():
			return fs.SkipDir
		case accounted[rel] || d.IsDir():
			return nil
		}
		unsaved = append(unsaved, rel)
		return nil
	})
	if err != nil || len(unsaved) == 0 {
		return nil, err
	}
	reasons := []string{fmt.Sprintf("%s is on disk but neither saved nor ignored", strings.Join(unsaved[:min(len(unsaved), unsavedReported)], ", "))}
	if more := len(unsaved) - unsavedReported; more > 0 {
		reasons = append(reasons, fmt.Sprintf("and %d more unsaved paths", more))
	}
	return reasons, nil
}

var gitOperationMarkers = []string{"MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "BISECT_LOG", "BISECT_START", "rebase-merge", "rebase-apply", "sequencer", "MERGE_MSG", "SQUASH_MSG"}

const DelegationOwnerFile = "attn-delegation-owner"

var disposableWorktreeFiles = []string{"gitdir", "commondir", "HEAD", "index", "ORIG_HEAD", "REBASE_HEAD", "FETCH_HEAD", "COMMIT_EDITMSG", "AUTO_MERGE", "fsmonitor--daemon", "fsmonitor--daemon.ipc", DelegationOwnerFile}

func inspectWorktreeGitDir(ctx context.Context, c *Client, gitDir string) (map[string]string, []string, error) {
	entries, err := os.ReadDir(gitDir)
	if err != nil {
		return nil, nil, err
	}
	setup := map[string]string{}
	var reasons []string
	for _, entry := range entries {
		name := entry.Name()
		switch {
		case slices.Contains(disposableWorktreeFiles, name), strings.HasPrefix(name, "sharedindex."):
		case name == "logs" || name == "refs":
			err := filepath.WalkDir(filepath.Join(gitDir, name), func(path string, d fs.DirEntry, err error) error {
				if err != nil || d.IsDir() {
					return err
				}
				rel, _ := filepath.Rel(gitDir, path)
				if rel != filepath.Join("logs", "HEAD") {
					reasons = append(reasons, "worktree-local "+filepath.ToSlash(rel))
				}
				return nil
			})
			if err != nil {
				return nil, nil, err
			}
		case name == "info":
			infos, err := os.ReadDir(filepath.Join(gitDir, name))
			if err != nil {
				return nil, nil, err
			}
			for _, info := range infos {
				if info.Name() != setupSparse || !info.Type().IsRegular() {
					reasons = append(reasons, "info/"+info.Name()+" in the worktree's Git directory")
					continue
				}
				content, err := os.ReadFile(filepath.Join(gitDir, name, setupSparse))
				if err != nil {
					return nil, nil, err
				}
				setup[setupSparse] = string(content)
			}
		case name == setupWorktreeConfig:
			file := filepath.Join(gitDir, name)
			keys, err := c.Output(ctx, OpMetadata, gitDir, "config", "--file", file, "--name-only", "--list", "-z")
			if err != nil {
				return nil, nil, err
			}
			for _, key := range splitNUL(keys) {
				if !slices.Contains(supportedWorktreeConfig, strings.ToLower(key)) {
					reasons = append(reasons, "private setting "+key+" in config.worktree")
				}
			}
			content, err := os.ReadFile(file)
			if err != nil {
				return nil, nil, err
			}
			setup[setupWorktreeConfig] = string(content)
		case name == "locked":
			reasons = append(reasons, "the worktree is locked")
		case strings.HasSuffix(name, ".lock"), slices.Contains(gitOperationMarkers, name):
			reasons = append(reasons, "a Git operation is in progress ("+name+")")
		default:
			reasons = append(reasons, name+" in the worktree's Git directory")
		}
	}
	return setup, reasons, nil
}

func (c *Client) reflogOnlyCommits(ctx context.Context, root, gitDir, commonDir string) (int, error) {
	own, err := reflogCommits(filepath.Join(gitDir, "logs", "HEAD"))
	if err != nil || len(own) == 0 {
		return 0, err
	}
	var stdin bytes.Buffer
	for _, oid := range own {
		stdin.WriteString(oid + "\n")
	}
	err = filepath.WalkDir(filepath.Join(commonDir, "logs"), func(path string, d fs.DirEntry, err error) error {
		if errors.Is(err, fs.ErrNotExist) {
			return nil
		}
		if err != nil || d.IsDir() {
			return err
		}
		kept, err := reflogCommits(path)
		for _, oid := range kept {
			stdin.WriteString("^" + oid + "\n")
		}
		return err
	})
	if err != nil {
		return 0, err
	}
	out, err := c.outputWithEnv(ctx, OpMetadata, root, nil, &stdin, "rev-list", "--ignore-missing", "--stdin", "--not", "--all")
	if err != nil {
		return 0, err
	}
	return len(strings.Fields(string(out))), nil
}

func reflogCommits(path string) ([]string, error) {
	content, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var oids []string
	for _, line := range strings.Split(string(content), "\n") {
		fields := strings.Fields(line)
		for _, oid := range fields[:min(2, len(fields))] {
			if strings.Trim(oid, "0") != "" && !slices.Contains(oids, oid) {
				oids = append(oids, oid)
			}
		}
	}
	return oids, nil
}

func (c *Client) hashFiles(ctx context.Context, root string, paths []string, write bool) ([]treeEntry, []string, error) {
	var entries []treeEntry
	var regular []int
	var reasons []string
	hashArgs := []string{"hash-object", "--no-filters"}
	if write {
		hashArgs = append(hashArgs, "-w")
	}
	realDirs := map[string]bool{".": true}
	for _, path := range paths {
		if !insideRealDirs(root, path, realDirs) {
			continue
		}
		info, err := os.Lstat(filepath.Join(root, path))
		switch {
		case errors.Is(err, fs.ErrNotExist) || errors.Is(err, syscall.ENOTDIR) || (err == nil && info.IsDir()):
			continue
		case err != nil:
			reasons = append(reasons, fmt.Sprintf("cannot read %s: %v", path, err))
		case strings.ContainsAny(path, "\n\r") || strings.HasPrefix(path, `"`):
			reasons = append(reasons, fmt.Sprintf("path %q cannot be named to git hash-object", path))
		case info.Mode()&fs.ModeSymlink != 0:
			target, err := os.Readlink(filepath.Join(root, path))
			if err != nil {
				reasons = append(reasons, fmt.Sprintf("cannot read %s: %v", path, err))
				continue
			}
			oid, err := c.outputWithEnv(ctx, OpDiff, root, nil, strings.NewReader(target), append(hashArgs, "--stdin")...)
			if err != nil {
				return nil, nil, err
			}
			entries = append(entries, treeEntry{Mode: "120000", Oid: strings.TrimSpace(string(oid)), Path: path})
		case info.Mode()&(fs.ModeSetuid|fs.ModeSetgid|fs.ModeSticky) != 0:
			reasons = append(reasons, fmt.Sprintf("%s carries setuid, setgid or sticky bits", path))
		case info.Mode().IsRegular():
			file, err := os.Open(filepath.Join(root, path))
			if err != nil {
				reasons = append(reasons, fmt.Sprintf("cannot read %s: %v", path, err))
				continue
			}
			file.Close()
			mode := "100644"
			if info.Mode()&0o111 != 0 {
				mode = "100755"
			}
			regular = append(regular, len(entries))
			entries = append(entries, treeEntry{Mode: mode, Path: path, Perm: info.Mode().Perm()})
		default:
			reasons = append(reasons, fmt.Sprintf("%s is a %s, not a file or symlink", path, info.Mode().Type()))
		}
	}
	if len(reasons) > 0 || len(regular) == 0 {
		return entries, reasons, nil
	}
	var stdin bytes.Buffer
	for _, i := range regular {
		stdin.WriteString(entries[i].Path + "\n")
	}
	out, err := c.outputWithEnv(ctx, OpDiff, root, nil, &stdin, append(hashArgs, "--stdin-paths")...)
	if err != nil {
		return nil, nil, err
	}
	oids := strings.Fields(string(out))
	if len(oids) != len(regular) {
		return nil, nil, fmt.Errorf("hash-object returned %d ids for %d files", len(oids), len(regular))
	}
	for n, i := range regular {
		entries[i].Oid = oids[n]
	}
	return entries, nil, nil
}

func insideRealDirs(root, path string, realDirs map[string]bool) bool {
	dir := filepath.Dir(path)
	if real, ok := realDirs[dir]; ok {
		return real
	}
	info, err := os.Lstat(filepath.Join(root, dir))
	real := err == nil && info.IsDir() && insideRealDirs(root, dir, realDirs)
	realDirs[dir] = real
	return real
}

func permissions(entries ...[]treeEntry) (file, exec fs.FileMode, exceptions map[string]fs.FileMode) {
	counts := map[string]map[fs.FileMode]int{"100644": {}, "100755": {}}
	for _, list := range entries {
		for _, entry := range list {
			if counts[entry.Mode] != nil {
				counts[entry.Mode][entry.Perm]++
			}
		}
	}
	common := func(mode string, fallback fs.FileMode) fs.FileMode {
		best := fallback
		for perm, n := range counts[mode] {
			if n > counts[mode][best] || (n == counts[mode][best] && perm < best) {
				best = perm
			}
		}
		return best
	}
	file, exec = common("100644", 0o644), common("100755", 0o755)
	for _, list := range entries {
		for _, entry := range list {
			if want := map[string]fs.FileMode{"100644": file, "100755": exec}[entry.Mode]; want != 0 && entry.Perm != want {
				if exceptions == nil {
					exceptions = map[string]fs.FileMode{}
				}
				exceptions[entry.Path] = entry.Perm
			}
		}
	}
	return file, exec, exceptions
}

func (c *Client) writeGeneration(ctx context.Context, live liveCheckout, cwd string) (string, error) {
	root := live.root
	env, done, err := c.privateIndex(ctx, root)
	if err != nil {
		return "", err
	}
	defer done()
	indexTree, err := c.outputWithEnv(ctx, OpDiff, root, env, nil, "write-tree")
	if err != nil {
		return "", err
	}
	index := strings.TrimSpace(string(indexTree))
	kept, err := c.treeEntries(ctx, root, index)
	if err != nil {
		return "", err
	}
	if diff := entriesDifference("index", live.state.Index, kept); diff != "" {
		return "", refuse("the index holds entries a tree cannot keep, such as intent-to-add: " + diff)
	}
	work, err := c.buildTree(ctx, root, live.state.Work)
	if err != nil {
		return "", err
	}
	untracked, err := c.buildTree(ctx, root, live.state.Untracked)
	if err != nil {
		return "", err
	}
	fileMode, execMode, modes := permissions(live.state.Work, live.state.Untracked)
	manifest, err := json.Marshal(savedManifest{Version: manifestVersion, Head: live.state.Head, Branch: live.state.Branch, Cwd: cwd, Skip: live.state.Skip, EmptyDirs: live.state.EmptyDirs, FileMode: fileMode, ExecMode: execMode, Modes: modes})
	if err != nil {
		return "", err
	}
	parts := []string{"040000 tree " + index + "\t" + partIndex, "040000 tree " + work + "\t" + partWork, "040000 tree " + untracked + "\t" + partUntracked}
	blobs := map[string]string{partManifest: string(manifest)}
	for name, content := range live.state.Setup {
		blobs[name] = content
	}
	for name, content := range blobs {
		oid, err := c.outputWithEnv(ctx, OpMetadata, root, nil, strings.NewReader(content), "hash-object", "-w", "--stdin")
		if err != nil {
			return "", err
		}
		parts = append(parts, "100644 blob "+strings.TrimSpace(string(oid))+"\t"+name)
	}
	tree, err := c.outputWithEnv(ctx, OpMetadata, root, nil, strings.NewReader(strings.Join(parts, "\x00")+"\x00"), "mktree", "-z")
	if err != nil {
		return "", err
	}
	commit, err := c.outputWithEnv(ctx, OpMetadata, root, savedCheckoutIdentity, nil, "commit-tree", "--no-gpg-sign", strings.TrimSpace(string(tree)), "-p", live.state.Head, "-m", "attn saved checkout "+root)
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(string(commit)), nil
}

func (c *Client) buildTree(ctx context.Context, root string, entries []treeEntry) (string, error) {
	dir, err := os.MkdirTemp("", "attn-checkout-index-")
	if err != nil {
		return "", err
	}
	defer os.RemoveAll(dir)
	env := map[string]string{"GIT_INDEX_FILE": filepath.Join(dir, "index")}
	var info strings.Builder
	for _, entry := range entries {
		info.WriteString(entry.Mode + " " + entry.Oid + "\t" + entry.Path + "\x00")
	}
	if _, err := c.outputWithEnv(ctx, OpDiff, root, env, strings.NewReader(info.String()), "update-index", "-z", "--add", "--index-info"); err != nil {
		return "", err
	}
	tree, err := c.outputWithEnv(ctx, OpDiff, root, env, nil, "write-tree")
	return strings.TrimSpace(string(tree)), err
}

func (c *Client) treeEntries(ctx context.Context, dir, tree string) ([]treeEntry, error) {
	out, err := c.outputWithEnv(ctx, OpDiff, dir, nil, nil, "ls-tree", "-r", "-z", "--full-tree", tree)
	if err != nil {
		return nil, err
	}
	var entries []treeEntry
	for _, record := range splitNUL(out) {
		meta, path, _ := strings.Cut(record, "\t")
		fields := strings.Fields(meta)
		if len(fields) != 3 {
			return nil, fmt.Errorf("ls-tree record %q", record)
		}
		entries = append(entries, treeEntry{Mode: fields[0], Oid: fields[2], Path: path})
	}
	return entries, nil
}

func (c *Client) readGeneration(ctx context.Context, dir, commit string) (generation, error) {
	objects, err := c.outputWithEnv(ctx, OpDiff, dir, noLazyFetch, nil, "rev-list", "--objects", "--no-walk", "--filter=blob:none", commit)
	if err != nil {
		return generation{}, refuse(fmt.Sprintf("generation %s is incomplete: %v", commit, err))
	}
	var ids []string
	for _, line := range strings.Split(strings.TrimSpace(string(objects)), "\n") {
		id, _, _ := strings.Cut(line, " ")
		ids = append(ids, id)
	}
	top, err := c.outputWithEnv(ctx, OpMetadata, dir, nil, nil, "ls-tree", "-z", commit)
	if err != nil {
		return generation{}, err
	}
	trees := map[string]string{}
	var blobNames, blobSpecs []string
	for _, record := range splitNUL(top) {
		meta, name, _ := strings.Cut(record, "\t")
		fields := strings.Fields(meta)
		if len(fields) != 3 {
			return generation{}, fmt.Errorf("ls-tree record %q", record)
		}
		if fields[1] == "tree" {
			trees[name] = fields[2]
		} else {
			blobNames = append(blobNames, name)
			blobSpecs = append(blobSpecs, fields[2])
		}
	}
	ids = append(ids, blobSpecs...)
	workEntries, err := c.treeEntries(ctx, dir, trees[partWork])
	if err != nil {
		return generation{}, err
	}
	untrackedEntries, err := c.treeEntries(ctx, dir, trees[partUntracked])
	if err != nil {
		return generation{}, err
	}
	for _, entries := range [][]treeEntry{workEntries, untrackedEntries} {
		for _, entry := range entries {
			ids = append(ids, entry.Oid)
		}
	}
	checked, err := c.outputWithEnv(ctx, OpDiff, dir, noLazyFetch, strings.NewReader(strings.Join(ids, "\n")+"\n"), "cat-file", "--batch-check")
	if err != nil {
		return generation{}, err
	}
	if bytes.Contains(checked, []byte(" missing\n")) {
		return generation{}, refuse(fmt.Sprintf("generation %s is incomplete: objects are missing", commit))
	}
	blobs, err := c.ReadBlobs(ctx, dir, blobSpecs)
	if err != nil {
		return generation{}, err
	}
	gen := generation{indexTree: trees[partIndex], workTree: trees[partWork], state: savedState{Setup: map[string]string{}}}
	var manifest savedManifest
	for i, name := range blobNames {
		if name == partManifest {
			if err := json.Unmarshal(blobs[i].Content, &manifest); err != nil {
				return generation{}, err
			}
			continue
		}
		gen.state.Setup[name] = string(blobs[i].Content)
	}
	if manifest.Version != manifestVersion || gen.indexTree == "" {
		return generation{}, refuse(fmt.Sprintf("generation %s has no supported manifest", commit))
	}
	gen.cwd = manifest.Cwd
	gen.state.Head, gen.state.Branch, gen.state.Skip, gen.state.EmptyDirs = manifest.Head, manifest.Branch, manifest.Skip, manifest.EmptyDirs
	gen.state.Work, gen.state.Untracked = workEntries, untrackedEntries
	if gen.state.Index, err = c.treeEntries(ctx, dir, trees[partIndex]); err != nil {
		return generation{}, err
	}
	for _, list := range []*[]treeEntry{&gen.state.Work, &gen.state.Untracked} {
		for i, entry := range *list {
			perm, ok := manifest.Modes[entry.Path]
			switch {
			case ok:
			case entry.Mode == "100644":
				perm = manifest.FileMode
			case entry.Mode == "100755":
				perm = manifest.ExecMode
			}
			(*list)[i].Perm = perm
		}
	}
	if _, err := c.outputWithEnv(ctx, OpMetadata, dir, nil, nil, "rev-parse", "--verify", manifest.Head+"^{commit}"); err != nil {
		return generation{}, refuse(fmt.Sprintf("saved HEAD %s is missing: %v", manifest.Head, err))
	}
	return gen, nil
}

func stateDifference(want, got savedState) string {
	switch {
	case want.Head != got.Head:
		return fmt.Sprintf("HEAD is %s, not %s", got.Head, want.Head)
	case want.Branch != got.Branch:
		return fmt.Sprintf("branch is %q, not %q", got.Branch, want.Branch)
	case !slices.Equal(want.Skip, got.Skip):
		return "the sparse selection differs"
	case !slices.Equal(want.EmptyDirs, got.EmptyDirs):
		return "the kept empty directory differs"
	}
	for _, name := range []string{setupSparse, setupWorktreeConfig} {
		if want.Setup[name] != got.Setup[name] {
			return name + " differs"
		}
	}
	if len(want.Setup) != len(got.Setup) {
		return "the worktree's setup differs"
	}
	for _, part := range []struct {
		name      string
		want, got []treeEntry
	}{{"index", want.Index, got.Index}, {"working tree", want.Work, got.Work}, {"untracked files", want.Untracked, got.Untracked}} {
		if diff := entriesDifference(part.name, part.want, part.got); diff != "" {
			return diff
		}
	}
	return ""
}

func entriesDifference(part string, want, got []treeEntry) string {
	wanted := make(map[string]treeEntry, len(want))
	for _, entry := range want {
		wanted[entry.Path] = entry
	}
	for _, entry := range got {
		if prior, ok := wanted[entry.Path]; !ok {
			return fmt.Sprintf("%s has %s that was not saved", part, entry.Path)
		} else if prior != entry {
			return fmt.Sprintf("%s differs at %s", part, entry.Path)
		}
		delete(wanted, entry.Path)
	}
	for path := range wanted {
		return fmt.Sprintf("%s lacks %s", part, path)
	}
	return ""
}
