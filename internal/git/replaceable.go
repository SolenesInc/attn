package git

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"strings"
)

// IgnoredEntries splits a checkout's ignored entries, as git ls-files --others --ignored --directory lists them, into
// those a removal may drop because a build or an install recreates them, and those that keep the checkout.
type IgnoredEntries struct {
	Replaceable []string
	Kept        []string
}

// cacheDirTagSignature opens a CACHEDIR.TAG file under the Cache Directory Tagging Specification
// (https://bford.info/cachedir/); Cargo writes one at the top of every target directory.
const cacheDirTagSignature = "Signature: 8a477f597d28d172789f06886806bc55"

type installedDir struct {
	name      string
	markers   []string
	manifests []string
}

var installedDirs = []installedDir{
	{name: "node_modules", markers: []string{".package-lock.json", ".modules.yaml", ".yarn-state.yml", ".yarn-integrity"}, manifests: []string{"package.json"}},
	{name: ".venv", markers: []string{"pyvenv.cfg"}, manifests: []string{"pyproject.toml", "requirements.txt", "uv.lock", "poetry.lock", "Pipfile"}},
	{name: "venv", markers: []string{"pyvenv.cfg"}, manifests: []string{"pyproject.toml", "requirements.txt", "uv.lock", "poetry.lock", "Pipfile"}},
	{name: "target", manifests: []string{"Cargo.toml"}},
}

var systemLitter = []string{".DS_Store"}

var bazelWorkspaceFiles = []string{"MODULE.bazel", "WORKSPACE.bazel", "WORKSPACE"}

// SortIgnored applies attn's one rule for which ignored entries of the checkout at root a removal may drop. A
// directory counts only as a whole: one that carries a valid CACHEDIR.TAG, along with anything inside it; an install
// directory such as node_modules or a Python venv whose package manager left its state file inside and whose manifest
// sits beside it unignored; a pnpm workspace member's node_modules whose workspace root holds that state; or a
// __pycache__ holding only compiled Python. A symlink counts only as the link, and only under an install or build
// directory's name with its manifest beside it, or as a bazel- link beside a Bazel workspace file; its target is
// never read. A folder that mixes such output with anything else is listed as one ignored entry under its own name,
// so it is kept. An empty directory holds nothing to lose. A file in vouched, which a plugin's restore copies back,
// is replaceable too while its source outside root holds the same bytes.
func SortIgnored(root string, ignored []string, vouched []Vouched) IgnoredEntries {
	ignoredSet := make(map[string]bool, len(ignored))
	for _, entry := range ignored {
		ignoredSet[strings.TrimSuffix(entry, "/")] = true
	}
	vouchedSet := make(map[string]Vouched, len(vouched))
	for _, entry := range vouched {
		vouchedSet[path.Clean(filepath.ToSlash(entry.Path))] = entry
	}
	var sorted IgnoredEntries
	for _, entry := range ignored {
		if replaceableIgnored(root, entry, ignoredSet) || vouchedIgnored(root, entry, vouchedSet) {
			sorted.Replaceable = append(sorted.Replaceable, entry)
		} else {
			sorted.Kept = append(sorted.Kept, entry)
		}
	}
	return sorted
}

func replaceableIgnored(root, entry string, ignored map[string]bool) bool {
	rel := strings.TrimSuffix(entry, "/")
	if rel == "" || rel == "." || strings.HasPrefix(rel, "../") {
		return false
	}
	full := filepath.Join(root, filepath.FromSlash(rel))
	info, err := os.Lstat(full)
	if err != nil {
		return false
	}
	dir, name := path.Split(rel)
	for at := path.Dir(rel); at != "." && at != "/"; at = path.Dir(at) {
		if hasCacheDirTag(filepath.Join(root, filepath.FromSlash(at))) {
			return true
		}
	}
	manifestBeside := func(manifests []string) bool {
		for _, manifest := range manifests {
			beside := path.Join(dir, manifest)
			if ignored[beside] {
				continue
			}
			if found, err := os.Lstat(filepath.Join(root, filepath.FromSlash(beside))); err == nil && found.Mode().IsRegular() {
				return true
			}
		}
		return false
	}
	switch {
	case info.Mode().IsRegular():
		for _, litter := range systemLitter {
			if name == litter {
				return true
			}
		}
		return false
	case info.Mode()&fs.ModeSymlink != 0:
		for _, installed := range installedDirs {
			if name == installed.name && manifestBeside(installed.manifests) {
				return true
			}
		}
		return strings.HasPrefix(name, "bazel-") && manifestBeside(bazelWorkspaceFiles)
	case !info.IsDir():
		return false
	case hasCacheDirTag(full), isEmptyDir(full):
		return true
	case name == "__pycache__":
		return holdsOnlyCompiledPython(full)
	case name == "node_modules" && manifestBeside([]string{"package.json"}) && inPnpmWorkspace(root, dir, ignored):
		return true
	}
	for _, installed := range installedDirs {
		if name != installed.name || len(installed.markers) == 0 || !manifestBeside(installed.manifests) {
			continue
		}
		for _, marker := range installed.markers {
			if _, err := os.Lstat(filepath.Join(full, marker)); err == nil {
				return true
			}
		}
	}
	return false
}

// Vouched is an ignored entry, relative to the checkout, that a plugin's restore makes again. From names the
// file outside the checkout that restore copies it from; without it, the vouch only holds restore to making the
// entry again, and never lets a removal drop what the rule keeps.
type Vouched struct {
	Path string
	From string
}

func vouchedIgnored(root, entry string, vouched map[string]Vouched) bool {
	rel := strings.TrimSuffix(entry, "/")
	claim, ok := vouched[rel]
	if rel == "" || rel == "." || rel == ".." || strings.HasPrefix(rel, "../") || !ok || claim.From == "" {
		return false
	}
	return SameBytes(filepath.Join(root, filepath.FromSlash(rel)), claim.From, root) == nil
}

// SameBytes returns nil when path and source are regular files holding the same bytes and source lies outside
// the checkout at root.
func SameBytes(path, source, root string) error {
	if !filepath.IsAbs(source) {
		return fmt.Errorf("source %s is not an absolute path", source)
	}
	if inside(CanonicalizePath(root), CanonicalizePath(source)) {
		return fmt.Errorf("source %s is inside the checkout", source)
	}
	want, err := regularFileBytes(source)
	if err != nil {
		return fmt.Errorf("source %s: %w", source, err)
	}
	got, err := regularFileBytes(path)
	if err != nil {
		return err
	}
	if !bytes.Equal(want, got) {
		return fmt.Errorf("does not hold the same bytes as %s", source)
	}
	return nil
}

// FileSum is the hex sha256 of the regular file at path.
func FileSum(path string) (string, error) {
	body, err := regularFileBytes(path)
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(body)
	return hex.EncodeToString(sum[:]), nil
}

func inside(root, path string) bool {
	rel, err := filepath.Rel(root, path)
	return err == nil && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator))
}

func regularFileBytes(path string) ([]byte, error) {
	info, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, fmt.Errorf("%s is not a regular file", path)
	}
	return os.ReadFile(path)
}

func holdsOnlyCompiledPython(dir string) bool {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return false
	}
	for _, entry := range entries {
		if !entry.Type().IsRegular() || path.Ext(entry.Name()) != ".pyc" {
			return false
		}
	}
	return true
}

func inPnpmWorkspace(root, dir string, ignored map[string]bool) bool {
	for at := path.Clean(dir); ; at = path.Dir(at) {
		workspace := path.Join(at, "pnpm-workspace.yaml")
		state := path.Join(at, "node_modules", ".modules.yaml")
		if !ignored[workspace] && isRegularFile(filepath.Join(root, filepath.FromSlash(workspace))) && isRegularFile(filepath.Join(root, filepath.FromSlash(state))) {
			return true
		}
		if at == "." || at == "/" {
			return false
		}
	}
}

func isRegularFile(name string) bool {
	info, err := os.Lstat(name)
	return err == nil && info.Mode().IsRegular()
}

func isEmptyDir(dir string) bool {
	file, err := os.Open(dir)
	if err != nil {
		return false
	}
	defer file.Close()
	_, err = file.Readdirnames(1)
	return err == io.EOF
}

func hasCacheDirTag(dir string) bool {
	tag := filepath.Join(dir, "CACHEDIR.TAG")
	if info, err := os.Lstat(tag); err != nil || !info.Mode().IsRegular() {
		return false
	}
	file, err := os.Open(tag)
	if err != nil {
		return false
	}
	defer file.Close()
	head := make([]byte, len(cacheDirTagSignature))
	if _, err := io.ReadFull(file, head); err != nil {
		return false
	}
	return bytes.Equal(head, []byte(cacheDirTagSignature))
}
