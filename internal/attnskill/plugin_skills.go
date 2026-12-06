package attnskill

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"sync"
	"syscall"

	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/toolhome"
)

type PluginSkill struct {
	Plugin string
	Name   string
	Dir    string
}

type pluginSkillLedger struct {
	Version int                             `json:"version"`
	Targets map[string]pluginSkillLedgerRow `json:"targets"`
}

type pluginSkillLedgerRow struct {
	Plugin string            `json:"plugin"`
	Skill  string            `json:"skill"`
	Files  map[string]string `json:"files"`
}

var pluginSkillMu sync.Mutex

func SyncPluginSkills(dataDir string, skillsDirs func(homeDir string) ([]string, error), desired []PluginSkill) (bool, error) {
	if !userGlobalSkillSyncEnabled() {
		return false, nil
	}
	if strings.TrimSpace(dataDir) == "" {
		return true, fmt.Errorf("sync plugin skills: missing data directory")
	}
	homeDir, err := toolhome.Dir()
	if err != nil {
		return true, fmt.Errorf("resolve home directory for plugin skills: %w", err)
	}

	pluginSkillMu.Lock()
	defer pluginSkillMu.Unlock()

	ledgerPath := filepath.Join(dataDir, "plugin-skills.json")
	ledger, existed, err := loadPluginSkillLedger(ledgerPath)
	if err != nil {
		return true, err
	}

	dirs, unresolved := skillsDirs(homeDir)
	seenDirs := map[string]bool{}
	uniqueDirs := make([]string, 0, len(dirs))
	for _, dir := range dirs {
		clean := filepath.Clean(dir)
		if clean == "" || seenDirs[clean] {
			continue
		}
		seenDirs[clean] = true
		uniqueDirs = append(uniqueDirs, clean)
	}

	reserved := reservedPluginSkillNames()
	wanted := map[string]PluginSkill{}
	for _, dir := range uniqueDirs {
		for _, skill := range desired {
			name := strings.TrimSpace(skill.Name)
			if name == "" || name == "." || name == ".." || strings.ContainsAny(name, `/\`) || reserved[name] {
				continue
			}
			target := filepath.Clean(filepath.Join(dir, name))
			if _, exists := wanted[target]; !exists {
				wanted[target] = skill
			}
		}
	}

	var errs []error
	if unresolved != nil {
		errs = append(errs, unresolved)
	}

	for _, target := range slices.Sorted(maps.Keys(ledger.Targets)) {
		if _, keep := wanted[target]; keep {
			continue
		}
		if err := removeOwnedPluginSkill(target, ledger.Targets[target].Files); err != nil {
			errs = append(errs, fmt.Errorf("remove plugin skill %s: %w", target, err))
			continue
		}
		delete(ledger.Targets, target)
	}

	for _, target := range slices.Sorted(maps.Keys(wanted)) {
		skill := wanted[target]
		prevRow, tracked := ledger.Targets[target]
		nextFiles, keepTracked, err := syncOnePluginSkill(target, skill.Dir, prevRow.Files, tracked)
		if err != nil {
			errs = append(errs, fmt.Errorf("sync plugin skill %s from %s: %w", target, skill.Plugin, err))
			continue
		}
		if keepTracked && len(nextFiles) > 0 {
			ledger.Targets[target] = pluginSkillLedgerRow{
				Plugin: skill.Plugin,
				Skill:  skill.Name,
				Files:  nextFiles,
			}
		} else {
			delete(ledger.Targets, target)
		}
	}

	if err := savePluginSkillLedger(ledgerPath, ledger, existed); err != nil {
		errs = append(errs, err)
	}
	return true, errors.Join(errs...)
}

func reservedPluginSkillNames() map[string]bool {
	reserved := map[string]bool{"attn": true}
	for _, skill := range prompts.WorkflowSkills() {
		reserved[skill.Name] = true
	}
	return reserved
}

func loadPluginSkillLedger(path string) (pluginSkillLedger, bool, error) {
	empty := pluginSkillLedger{Version: 1, Targets: map[string]pluginSkillLedgerRow{}}
	data, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		return empty, false, nil
	}
	if err != nil {
		return empty, false, fmt.Errorf("read plugin skill ledger %s: %w", path, err)
	}
	var ledger pluginSkillLedger
	if err := json.Unmarshal(data, &ledger); err != nil {
		return empty, true, fmt.Errorf("parse plugin skill ledger %s: %w", path, err)
	}
	if ledger.Version == 0 {
		ledger.Version = 1
	}
	if ledger.Targets == nil {
		ledger.Targets = map[string]pluginSkillLedgerRow{}
	}
	return ledger, true, nil
}

func savePluginSkillLedger(path string, ledger pluginSkillLedger, existed bool) error {
	if len(ledger.Targets) == 0 {
		if existed {
			if err := os.Remove(path); err != nil && !errors.Is(err, os.ErrNotExist) {
				return fmt.Errorf("remove empty plugin skill ledger %s: %w", path, err)
			}
		}
		return nil
	}
	ledger.Version = 1
	encoded, err := json.MarshalIndent(ledger, "", "  ")
	if err != nil {
		return fmt.Errorf("encode plugin skill ledger: %w", err)
	}
	encoded = append(encoded, '\n')
	dir := filepath.Dir(path)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return fmt.Errorf("create plugin skill ledger dir %s: %w", dir, err)
	}
	tmp, err := os.CreateTemp(dir, ".plugin-skills-*.tmp")
	if err != nil {
		return fmt.Errorf("create plugin skill ledger temp file: %w", err)
	}
	tmpPath := tmp.Name()
	if _, err := tmp.Write(encoded); err != nil {
		_ = tmp.Close()
		_ = os.Remove(tmpPath)
		return fmt.Errorf("write plugin skill ledger temp file: %w", err)
	}
	if err := tmp.Close(); err != nil {
		_ = os.Remove(tmpPath)
		return fmt.Errorf("close plugin skill ledger temp file: %w", err)
	}
	if err := os.Rename(tmpPath, path); err != nil {
		_ = os.Remove(tmpPath)
		return fmt.Errorf("replace plugin skill ledger %s: %w", path, err)
	}
	return nil
}

func syncOnePluginSkill(target, sourceDir string, prevOwned map[string]string, tracked bool) (map[string]string, bool, error) {
	sourceFiles, err := readPluginSkillSource(sourceDir)
	if err != nil {
		return nil, tracked, err
	}

	info, err := os.Lstat(target)
	if !tracked {
		if err == nil {
			if !info.IsDir() {
				return nil, false, nil
			}
			if _, skillErr := os.Lstat(filepath.Join(target, "SKILL.md")); skillErr == nil {
				return nil, false, nil
			} else if !errors.Is(skillErr, os.ErrNotExist) {
				return nil, false, skillErr
			}
		} else if !errors.Is(err, os.ErrNotExist) {
			return nil, false, err
		}
	} else if err == nil && !info.IsDir() {
		return nil, false, nil
	} else if err != nil && !errors.Is(err, os.ErrNotExist) {
		return nil, tracked, err
	}

	if err := os.MkdirAll(target, 0o755); err != nil {
		return nil, tracked, fmt.Errorf("create plugin skill directory %s: %w", target, err)
	}

	var pruneDirs []string
	for _, rel := range slices.Sorted(maps.Keys(prevOwned)) {
		if _, stillWanted := sourceFiles[rel]; stillWanted {
			continue
		}
		removed, err := removeIfMatchingHash(filepath.Join(target, filepath.FromSlash(rel)), prevOwned[rel])
		if err != nil {
			return nil, tracked, err
		}
		if removed {
			pruneDirs = append(pruneDirs, ancestorDirs(target, filepath.Dir(filepath.Join(target, filepath.FromSlash(rel))))...)
		}
	}

	nextOwned := map[string]string{}
	for _, rel := range slices.Sorted(maps.Keys(sourceFiles)) {
		content, executable := sourceFiles[rel].content, sourceFiles[rel].executable
		wantHash := sha256Hex(content)
		dest := filepath.Join(target, filepath.FromSlash(rel))

		destInfo, statErr := os.Lstat(dest)
		switch {
		case errors.Is(statErr, os.ErrNotExist):
			if err := os.MkdirAll(filepath.Dir(dest), 0o755); err != nil {
				return nil, tracked, fmt.Errorf("create skill dir %s: %w", filepath.Dir(dest), err)
			}
			if err := os.WriteFile(dest, content, sourceFiles[rel].mode()); err != nil {
				return nil, tracked, fmt.Errorf("write skill file %s: %w", dest, err)
			}
			nextOwned[rel] = wantHash
		case statErr != nil:
			return nil, tracked, statErr
		case !destInfo.Mode().IsRegular():
			continue
		default:
			prevHash, wasOwned := prevOwned[rel]
			if !wasOwned {
				continue
			}
			current, err := os.ReadFile(dest)
			if err != nil {
				return nil, tracked, fmt.Errorf("read installed skill file %s: %w", dest, err)
			}
			if sha256Hex(current) != prevHash {
				continue
			}
			if !bytes.Equal(current, content) {
				if err := os.WriteFile(dest, content, 0o644); err != nil {
					return nil, tracked, fmt.Errorf("update skill file %s: %w", dest, err)
				}
			}
			if err := mirrorExecuteBits(dest, destInfo.Mode(), executable); err != nil {
				return nil, tracked, fmt.Errorf("set the mode of skill file %s: %w", dest, err)
			}
			nextOwned[rel] = wantHash
		}
	}

	pruneEmptyDirs(pruneDirs)
	return nextOwned, len(nextOwned) > 0, nil
}

func removeOwnedPluginSkill(target string, owned map[string]string) error {
	var pruneDirs []string
	for _, rel := range slices.Sorted(maps.Keys(owned)) {
		full := filepath.Join(target, filepath.FromSlash(rel))
		removed, err := removeIfMatchingHash(full, owned[rel])
		if err != nil {
			return err
		}
		if removed {
			pruneDirs = append(pruneDirs, ancestorDirs(target, filepath.Dir(full))...)
		}
	}
	pruneDirs = append(pruneDirs, filepath.Clean(target))
	pruneEmptyDirs(pruneDirs)
	return nil
}

func removeIfMatchingHash(fullPath, expectedHash string) (bool, error) {
	info, err := os.Lstat(fullPath)
	if errors.Is(err, os.ErrNotExist) || errors.Is(err, syscall.ENOTDIR) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	if !info.Mode().IsRegular() {
		return false, nil
	}
	content, err := os.ReadFile(fullPath)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return false, nil
		}
		return false, err
	}
	if sha256Hex(content) != expectedHash {
		return false, nil
	}
	if err := os.Remove(fullPath); err != nil && !errors.Is(err, os.ErrNotExist) {
		return false, err
	}
	return true, nil
}

func ancestorDirs(root, dir string) []string {
	root = filepath.Clean(root)
	current := filepath.Clean(dir)
	var dirs []string
	for {
		if current == root {
			dirs = append(dirs, root)
			return dirs
		}
		rel, err := filepath.Rel(root, current)
		if err != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
			return dirs
		}
		dirs = append(dirs, current)
		parent := filepath.Dir(current)
		if parent == current {
			return dirs
		}
		current = parent
	}
}

func pruneEmptyDirs(dirs []string) {
	if len(dirs) == 0 {
		return
	}
	seen := map[string]bool{}
	unique := make([]string, 0, len(dirs))
	for _, dir := range dirs {
		clean := filepath.Clean(dir)
		if clean == "" || seen[clean] {
			continue
		}
		seen[clean] = true
		unique = append(unique, clean)
	}
	sort.Slice(unique, func(i, j int) bool {
		if len(unique[i]) != len(unique[j]) {
			return len(unique[i]) > len(unique[j])
		}
		return unique[i] > unique[j]
	})
	for _, dir := range unique {
		entries, err := os.ReadDir(dir)
		if err == nil && len(entries) == 0 {
			_ = os.Remove(dir)
		}
	}
}

type pluginSkillFile struct {
	content    []byte
	executable bool
}

func (f pluginSkillFile) mode() fs.FileMode {
	if f.executable {
		return 0o755
	}
	return 0o644
}

func mirrorExecuteBits(path string, installed fs.FileMode, executable bool) error {
	perm := installed.Perm() &^ 0o111
	if executable {
		perm |= (perm & 0o444) >> 2
	}
	if perm == installed.Perm() {
		return nil
	}
	return os.Chmod(path, perm)
}

func readPluginSkillSource(dir string) (map[string]pluginSkillFile, error) {
	root, err := filepath.EvalSymlinks(dir)
	if err != nil {
		return nil, fmt.Errorf("resolve skill directory %s: %w", dir, err)
	}
	files := map[string]pluginSkillFile{}
	err = filepath.WalkDir(root, func(current string, entry fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if current == root {
			return nil
		}
		if strings.HasPrefix(entry.Name(), ".") {
			if entry.IsDir() {
				return filepath.SkipDir
			}
			return nil
		}
		if entry.Type()&os.ModeSymlink != 0 {
			return fmt.Errorf("skill directory %s contains symlink %s", dir, current)
		}
		rel, err := filepath.Rel(root, current)
		if err != nil {
			return err
		}
		if rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
			return fmt.Errorf("skill path %s escapes %s", current, dir)
		}
		if entry.IsDir() {
			return nil
		}
		if !entry.Type().IsRegular() {
			return nil
		}
		content, err := os.ReadFile(current)
		if err != nil {
			return fmt.Errorf("read skill file %s: %w", current, err)
		}
		info, err := entry.Info()
		if err != nil {
			return fmt.Errorf("stat skill file %s: %w", current, err)
		}
		files[filepath.ToSlash(rel)] = pluginSkillFile{content: content, executable: info.Mode()&0o111 != 0}
		return nil
	})
	if err != nil {
		return nil, err
	}
	if _, ok := files["SKILL.md"]; !ok {
		return nil, fmt.Errorf("skill directory %s is missing SKILL.md", dir)
	}
	return files, nil
}

func sha256Hex(content []byte) string {
	sum := sha256.Sum256(content)
	return hex.EncodeToString(sum[:])
}
