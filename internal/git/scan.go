package git

import (
	"bufio"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"sync"
	"time"
)

type Checkout struct {
	Path     string
	MainRepo string
	Origin   string
	// OtherRemotes are the URLs of the remotes besides origin, in config order.
	OtherRemotes []string
	Branch       string
}

type ScanRoot struct {
	Path  string
	Depth int
}

type CloneIndex struct {
	mu    sync.Mutex
	roots map[ScanRoot]*rootIndex
}

func (x *CloneIndex) Scan(roots []ScanRoot) []Checkout {
	x.mu.Lock()
	defer x.mu.Unlock()
	kept := make(map[ScanRoot]*rootIndex, len(roots))
	byPath := map[string]Checkout{}
	for _, root := range roots {
		root.Path = filepath.Clean(root.Path)
		index := kept[root]
		if index == nil {
			if index = x.roots[root]; index != nil {
				index.revalidate()
			} else {
				index = buildRootIndex(root)
			}
			kept[root] = index
		}
		for path, state := range index.checkouts {
			byPath[path] = state.checkout
		}
	}
	x.roots = kept
	checkouts := make([]Checkout, 0, len(byPath))
	for _, checkout := range byPath {
		checkouts = append(checkouts, checkout)
	}
	sort.Slice(checkouts, func(i, j int) bool { return checkouts[i].Path < checkouts[j].Path })
	return checkouts
}

var skippedFolders = map[string]bool{"node_modules": true, "target": true, "vendor": true, "dist": true, "build": true}

type rootIndex struct {
	root      ScanRoot
	folders   map[string]folderState
	checkouts map[string]checkoutState
}

type folderState struct {
	depth    int
	modified time.Time
}

type checkoutState struct {
	checkout     Checkout
	config, head time.Time
}

func buildRootIndex(root ScanRoot) *rootIndex {
	index := &rootIndex{root: root, folders: map[string]folderState{}, checkouts: map[string]checkoutState{}}
	index.walk(root.Path, 0)
	return index
}

func (x *rootIndex) walk(dir string, depth int) {
	x.folders[dir] = folderState{depth: depth, modified: modifiedAt(dir)}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return
	}
	if slices.ContainsFunc(entries, func(entry os.DirEntry) bool { return entry.Name() == ".git" }) {
		x.load(dir)
		return
	}
	if depth == x.root.Depth {
		return
	}
	for _, entry := range entries {
		name := entry.Name()
		if entry.IsDir() && !strings.HasPrefix(name, ".") && !skippedFolders[name] {
			x.walk(filepath.Join(dir, name), depth+1)
		}
	}
}

func (x *rootIndex) revalidate() {
	var moved []string
	for path, state := range x.folders {
		if !modifiedAt(path).Equal(state.modified) {
			moved = append(moved, path)
		}
	}
	sort.Strings(moved)
	var rewalked []string
	for _, path := range moved {
		if under(path, rewalked) {
			continue
		}
		depth := x.folders[path].depth
		x.drop(path)
		x.walk(path, depth)
		rewalked = append(rewalked, path)
	}
	for path, state := range x.checkouts {
		files, ok := gitFilesOf(path)
		switch {
		case !ok:
			delete(x.checkouts, path)
		case !modifiedAt(files.config).Equal(state.config) || !modifiedAt(files.head).Equal(state.head):
			x.load(path)
		}
	}
}

func under(path string, parents []string) bool {
	for _, parent := range parents {
		if strings.HasPrefix(path, parent+string(filepath.Separator)) {
			return true
		}
	}
	return false
}

func (x *rootIndex) drop(dir string) {
	inside := func(path string) bool { return path == dir || strings.HasPrefix(path, dir+string(filepath.Separator)) }
	for path := range x.folders {
		if inside(path) {
			delete(x.folders, path)
		}
	}
	for path := range x.checkouts {
		if inside(path) {
			delete(x.checkouts, path)
		}
	}
}

func (x *rootIndex) load(dir string) {
	files, ok := gitFilesOf(dir)
	if !ok {
		return
	}
	origin, others := readRemoteURLs(files.config)
	x.checkouts[dir] = checkoutState{
		checkout: Checkout{Path: dir, MainRepo: files.mainRepo, Origin: origin, OtherRemotes: others, Branch: readHeadBranch(files.head)},
		config:   modifiedAt(files.config),
		head:     modifiedAt(files.head),
	}
}

type gitFiles struct {
	config, head, mainRepo string
}

func gitFilesOf(dir string) (gitFiles, bool) {
	dotGit := filepath.Join(dir, ".git")
	info, err := os.Lstat(dotGit)
	if err != nil {
		return gitFiles{}, false
	}
	if info.IsDir() {
		return gitFiles{config: filepath.Join(dotGit, "config"), head: filepath.Join(dotGit, "HEAD")}, true
	}
	pointer, err := os.ReadFile(dotGit)
	if err != nil {
		return gitFiles{}, false
	}
	gitDir := strings.TrimSpace(strings.TrimPrefix(strings.TrimSpace(string(pointer)), "gitdir:"))
	if !filepath.IsAbs(gitDir) {
		gitDir = filepath.Join(dir, gitDir)
	}
	files := gitFiles{config: filepath.Join(gitDir, "config"), head: filepath.Join(gitDir, "HEAD")}
	if filepath.Base(filepath.Dir(gitDir)) == "worktrees" {
		common := filepath.Dir(filepath.Dir(gitDir))
		files.config = filepath.Join(common, "config")
		files.mainRepo = filepath.Dir(common)
	}
	return files, true
}

func modifiedAt(path string) time.Time {
	info, err := os.Stat(path)
	if err != nil {
		return time.Time{}
	}
	return info.ModTime()
}

func ReadOriginURL(dir string) string {
	files, ok := gitFilesOf(dir)
	if !ok {
		return ""
	}
	return readOriginURL(files.config)
}

func readOriginURL(config string) string {
	origin, _ := readRemoteURLs(config)
	return origin
}

// readRemoteURLs reads each remote's first url from a git config: origin's, and the others' in the order the config
// lists them.
func readRemoteURLs(config string) (string, []string) {
	file, err := os.Open(config)
	if err != nil {
		return "", nil
	}
	defer file.Close()
	var origin string
	var others []string
	remote, seen := "", false
	lines := bufio.NewScanner(file)
	for lines.Scan() {
		line := strings.TrimSpace(lines.Text())
		if strings.HasPrefix(line, "[") {
			name, isRemote := strings.CutPrefix(line, "[remote \"")
			remote, seen = "", false
			if name, closed := strings.CutSuffix(name, "\"]"); isRemote && closed {
				remote = name
			}
			continue
		}
		if key, value, ok := strings.Cut(line, "="); remote != "" && !seen && ok && strings.TrimSpace(key) == "url" {
			seen = true
			if remote == "origin" {
				origin = strings.TrimSpace(value)
			} else {
				others = append(others, strings.TrimSpace(value))
			}
		}
	}
	return origin, others
}

func readHeadBranch(head string) string {
	content, err := os.ReadFile(head)
	if err != nil {
		return ""
	}
	ref, ok := strings.CutPrefix(strings.TrimSpace(string(content)), "ref: refs/heads/")
	if !ok {
		return ""
	}
	return ref
}
