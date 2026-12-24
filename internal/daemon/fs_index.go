package daemon

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"sort"
	"strings"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
)

const maxFsIndexEntries = 25000

func (d *Daemon) handleFsIndex(client *wsClient, requestID, rawRoot string, extensions []string) {
	var files []string
	var truncated bool
	root, err := d.resolveFsRoot(client, rawRoot)
	others := d.notebooksOfOthers(client.selectedProfile())
	if err == nil {
		err = others.refuse(root)
	}
	if err == nil && !inDataFolder(root) {
		others.others = append(others.others, folderOnDiskAt(config.DataDir()))
	}
	if err == nil {
		files, truncated, err = d.indexRoot(root, others, maxFsIndexEntries, extensions)
	}
	msg := protocol.FsIndexResultMessage{
		Event:     protocol.EventFsIndexResult,
		RequestID: requestID,
		Success:   err == nil,
		Root:      root,
		Files:     files,
		Truncated: truncated,
	}
	if err != nil {
		msg.Error = protocol.Ptr(err.Error())
		msg.Files = []string{}
	}
	d.sendToClient(client, msg)
}

func normalizeExtensions(extensions []string) []string {
	normalized := make([]string, 0, len(extensions))
	for _, ext := range extensions {
		ext = strings.ToLower(strings.TrimSpace(strings.TrimPrefix(strings.TrimSpace(ext), ".")))
		if ext != "" {
			normalized = append(normalized, ext)
		}
	}
	return normalized
}

func matchesExtension(name string, extensions []string) bool {
	if len(extensions) == 0 {
		return true
	}
	ext := strings.ToLower(strings.TrimPrefix(filepath.Ext(name), "."))
	if ext == "" {
		return false
	}
	for _, want := range extensions {
		if ext == want {
			return true
		}
	}
	return false
}

func skippedPath(rel string) bool {
	for _, segment := range strings.Split(rel, "/") {
		if skippedDirName(segment) {
			return true
		}
	}
	return false
}

func skippedDirName(name string) bool {
	return name == ".git"
}

func (d *Daemon) indexRoot(root string, others notebooksOfOthers, cap int, extensions []string) ([]string, bool, error) {
	info, err := os.Stat(root)
	if err != nil {
		return nil, false, err
	}
	if !info.IsDir() {
		return nil, false, fmt.Errorf("root %s is not a directory", root)
	}
	wanted := normalizeExtensions(extensions)
	if files, truncated, ok, gitErr := d.indexRootViaGit(root, others, cap, wanted); gitErr != nil {
		return nil, false, gitErr
	} else if ok {
		return files, truncated, nil
	}
	return indexRootViaWalk(root, others, cap, wanted)
}

func (d *Daemon) indexRootViaGit(root string, others notebooksOfOthers, cap int, extensions []string) (files []string, truncated bool, ok bool, admissionErr error) {
	out, err := gitValue(context.Background(), d.gitExecution(), gitTask{Kind: gitTaskFileIndex, Lane: gitInteractive}, func(ctx context.Context, client *git.Client) ([]byte, error) {
		return client.Output(ctx, git.OpMetadata, root, "ls-files", "-z", "--cached", "--others", "--exclude-standard")
	})
	if err != nil {
		var saturated *ErrGitQueueSaturated
		if errors.As(err, &saturated) {
			return nil, false, false, err
		}
		return nil, false, false, nil
	}

	seen := make(map[string]struct{})
	held := others.foldersHeldUnder(root)
	for _, rel := range strings.Split(string(out), "\x00") {
		if rel == "" || skippedPath(rel) || !matchesExtension(rel, extensions) || held(path.Dir(rel)) {
			continue
		}
		if _, dup := seen[rel]; dup {
			continue
		}
		info, statErr := os.Lstat(filepath.Join(root, filepath.FromSlash(rel)))
		if statErr != nil || !info.Mode().IsRegular() {
			continue
		}
		if len(files) >= cap {
			truncated = true
			break
		}
		seen[rel] = struct{}{}
		files = append(files, rel)
	}
	sort.Strings(files)
	return files, truncated, true, nil
}

func indexRootViaWalk(root string, others notebooksOfOthers, cap int, extensions []string) ([]string, bool, error) {
	var files []string
	truncated := false
	top := canonicalizeForComparison(root)
	err := filepath.WalkDir(root, func(at string, d fs.DirEntry, err error) error {
		if err != nil {
			if d != nil && d.IsDir() {
				return fs.SkipDir
			}
			return nil
		}
		if at == root {
			return nil
		}
		name := d.Name()
		if d.IsDir() {
			if skippedDirName(name) || name == "node_modules" {
				return fs.SkipDir
			}
			if len(others.others) == 0 {
				return nil
			}
			if info, err := d.Info(); err != nil || others.startAt(top+strings.TrimPrefix(at, root), info) {
				return fs.SkipDir
			}
			return nil
		}
		if !d.Type().IsRegular() {
			return nil
		}
		if !matchesExtension(name, extensions) {
			return nil
		}
		if len(files) >= cap {
			truncated = true
			return fs.SkipAll
		}
		rel, relErr := filepath.Rel(root, at)
		if relErr != nil {
			return nil
		}
		files = append(files, filepath.ToSlash(rel))
		return nil
	})
	if err != nil {
		return nil, false, err
	}
	sort.Strings(files)
	return files, truncated, nil
}
