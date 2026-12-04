package attnskill

import (
	"bytes"
	"crypto/sha1"
	_ "embed"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/toolhome"
)

var attnSkillFiles = prompts.AttnSkillFiles()

const harnessSkillSyncEnv = "ATTN_HARNESS_SKILL_SYNC"

func installBundledSkill(files fs.FS, skillDir string) error {
	expected := map[string]bool{}
	err := fs.WalkDir(files, ".", func(path string, entry fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		target := filepath.Join(skillDir, filepath.FromSlash(path))
		expected[target] = true
		if entry.IsDir() {
			if err := os.MkdirAll(target, 0o755); err != nil {
				return fmt.Errorf("create attn skill directory %s: %w", target, err)
			}
			return nil
		}

		content, err := fs.ReadFile(files, path)
		if err != nil {
			return fmt.Errorf("read bundled attn skill file %s: %w", path, err)
		}
		if current, err := os.ReadFile(target); err == nil && string(current) == string(content) {
			return nil
		} else if err != nil && !os.IsNotExist(err) {
			return fmt.Errorf("read installed attn skill file %s: %w", target, err)
		}
		if err := os.WriteFile(target, content, 0o644); err != nil {
			return fmt.Errorf("write attn skill file %s: %w", target, err)
		}
		return nil
	})
	if err != nil {
		return err
	}
	return pruneOrphanedSkillFiles(skillDir, expected)
}

func pruneOrphanedSkillFiles(skillDir string, expected map[string]bool) error {
	return filepath.WalkDir(skillDir, func(path string, entry fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			if os.IsNotExist(walkErr) {
				return nil
			}
			return walkErr
		}
		if expected[path] {
			return nil
		}
		if entry.IsDir() {
			if err := os.RemoveAll(path); err != nil {
				return fmt.Errorf("remove orphaned attn skill directory %s: %w", path, err)
			}
			return fs.SkipDir
		}
		if err := os.Remove(path); err != nil {
			return fmt.Errorf("remove orphaned attn skill file %s: %w", path, err)
		}
		return nil
	})
}

func SkillFile(relative string) ([]byte, error) {
	return fs.ReadFile(attnSkillFiles, path.Join("attn_skill", relative))
}

func SkillReferenceNames() []string {
	entries, err := fs.ReadDir(attnSkillFiles, "attn_skill/references")
	if err != nil {
		return nil
	}
	names := make([]string, 0, len(entries))
	for _, entry := range entries {
		if entry.IsDir() || !strings.HasSuffix(entry.Name(), ".md") {
			continue
		}
		names = append(names, strings.TrimSuffix(entry.Name(), ".md"))
	}
	return names
}

func userGlobalSkillSyncEnabled() bool {
	instance := config.Instance()
	if instance == "" || instance == "dev" {
		return true
	}
	return os.Getenv("ATTN_AUTOMATION") == "1" && os.Getenv(harnessSkillSyncEnv) == "1" && strings.TrimSpace(os.Getenv(toolhome.EnvVar)) != ""
}

func ReplaceRetiredAttnSkillWithPointer() (bool, []string, error) {
	if !userGlobalSkillSyncEnabled() {
		return false, nil, nil
	}
	homeDir, err := toolhome.Dir()
	if err != nil {
		return true, nil, fmt.Errorf("resolve home directory for the retired attn skill: %w", err)
	}
	pointer, err := SkillFile("SKILL.md")
	if err != nil {
		return true, nil, fmt.Errorf("read the attn skill pointer: %w", err)
	}
	var kept []string
	for _, root := range []string{".claude", ".agents"} {
		skillDir := filepath.Join(homeDir, root, "skills", "attn")
		replaced, err := replaceSkillWithPointerIfAttnInstalledAllOfIt(skillDir, pointer)
		if err != nil {
			return true, kept, err
		}
		if !replaced {
			kept = append(kept, skillDir)
		}
	}
	return true, kept, nil
}

//go:embed retired_attn_skill_blobs.txt
var retiredAttnSkillBlobList string

var retiredAttnSkillBlobs = sync.OnceValue(func() map[string]bool {
	blobs := map[string]bool{}
	for _, line := range strings.Split(strings.TrimSpace(retiredAttnSkillBlobList), "\n") {
		blobs[line] = true
	}
	return blobs
})

func gitBlobID(content []byte) string {
	sum := sha1.Sum(append([]byte(fmt.Sprintf("blob %d\x00", len(content))), content...))
	return hex.EncodeToString(sum[:])
}

func replaceSkillWithPointerIfAttnInstalledAllOfIt(skillDir string, pointer []byte) (bool, error) {
	info, err := os.Lstat(skillDir)
	if os.IsNotExist(err) {
		return true, nil
	}
	if err != nil || !info.IsDir() {
		return false, nil
	}
	skillFile := filepath.Join(skillDir, "SKILL.md")
	var checkedFiles, dirs []string
	attnInstalledAll, pointerInPlace := true, false
	err = filepath.WalkDir(skillDir, func(file string, entry fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if entry.IsDir() {
			dirs = append(dirs, file)
			return nil
		}
		if !entry.Type().IsRegular() {
			attnInstalledAll = false
			return fs.SkipAll
		}
		relative, err := filepath.Rel(skillDir, file)
		if err != nil {
			return err
		}
		content, err := os.ReadFile(file)
		if err != nil {
			return fmt.Errorf("read %s to check whether attn installed it: %w", file, err)
		}
		if file == skillFile && bytes.Equal(content, pointer) {
			pointerInPlace = true
			return nil
		}
		if !retiredAttnSkillBlobs()[gitBlobID(content)+" "+filepath.ToSlash(relative)] {
			attnInstalledAll = false
			return fs.SkipAll
		}
		checkedFiles = append(checkedFiles, file)
		return nil
	})
	if err != nil {
		return false, fmt.Errorf("check whether attn installed the skill at %s: %w", skillDir, err)
	}
	if !attnInstalledAll {
		return false, nil
	}
	if pointerInPlace && len(checkedFiles) == 0 {
		return true, nil
	}
	pausepoint.At(pausepoint.RetiredSkillChecked)
	if !pointerInPlace {
		if err := os.WriteFile(skillFile, pointer, 0o644); err != nil {
			return false, fmt.Errorf("write the attn skill pointer to %s: %w", skillFile, err)
		}
	}
	for _, file := range checkedFiles {
		if file == skillFile {
			continue
		}
		if err := os.Remove(file); err != nil && !os.IsNotExist(err) {
			return false, fmt.Errorf("remove the retired attn skill file %s: %w", file, err)
		}
	}
	for _, dir := range slices.Backward(dirs[1:]) {
		if err := os.Remove(dir); err != nil && !os.IsNotExist(err) {
			if entries, readErr := os.ReadDir(dir); readErr == nil && len(entries) > 0 {
				return false, nil
			}
			return false, fmt.Errorf("remove the retired attn skill directory %s: %w", dir, err)
		}
	}
	return true, nil
}

type Sync struct {
	Installed []string
	Uncleaned []Uncleaned
	Attempted bool
}

type Uncleaned struct {
	Dir string
	Err error
}

func EnsureWorkflowSkillsInstalled(skillsDirs func(homeDir string) ([]string, error), attnStack bool) (Sync, error) {
	return syncSkills(skillsDirs, func(skill prompts.BundledSkill) (managed, installed bool) {
		return true, !skill.Leaf || attnStack
	})
}

func InstallWorkflowSkill(skillsDirs func(homeDir string) ([]string, error)) (Sync, error) {
	return syncSkills(skillsDirs, func(skill prompts.BundledSkill) (managed, installed bool) {
		return !skill.Leaf, true
	})
}

func SyncAttnStack(skillsDirs func(homeDir string) ([]string, error), on bool) (Sync, error) {
	if !on {
		skillsDirs = resolvedOnly(skillsDirs)
	}
	return syncSkills(skillsDirs, func(skill prompts.BundledSkill) (managed, installed bool) {
		return skill.Leaf, on
	})
}

func resolvedOnly(skillsDirs func(homeDir string) ([]string, error)) func(homeDir string) ([]string, error) {
	return func(homeDir string) ([]string, error) {
		dirs, _ := skillsDirs(homeDir)
		return dirs, nil
	}
}

func syncSkills(skillsDirs func(homeDir string) ([]string, error), want func(prompts.BundledSkill) (managed, installed bool)) (Sync, error) {
	if !userGlobalSkillSyncEnabled() {
		return Sync{}, nil
	}
	result := Sync{Attempted: true}
	homeDir, err := toolhome.Dir()
	if err != nil {
		return result, fmt.Errorf("resolve home directory for workflow skills: %w", err)
	}
	dirs, unresolved := skillsDirs(homeDir)
	installs, removals := map[string]prompts.BundledSkill{}, map[string]prompts.BundledSkill{}
	for _, dir := range dirs {
		for _, skill := range prompts.WorkflowSkills() {
			managed, installed := want(skill)
			switch {
			case !managed:
			case installed:
				installs[filepath.Join(dir, skill.Name)] = skill
			default:
				removals[filepath.Join(dir, skill.Name)] = skill
			}
		}
	}
	for _, target := range slices.Sorted(maps.Keys(removals)) {
		err := removeBundledSkill(removals[target].Files, target)
		dir := filepath.Dir(target)
		if err == nil || slices.ContainsFunc(result.Uncleaned, func(u Uncleaned) bool { return u.Dir == dir }) {
			continue
		}
		var cause *fs.PathError
		if errors.As(err, &cause) {
			err = cause.Err
		}
		result.Uncleaned = append(result.Uncleaned, Uncleaned{Dir: dir, Err: err})
	}
	result.Installed = slices.Sorted(maps.Keys(installs))
	for _, target := range result.Installed {
		if err := installBundledSkill(installs[target].Files, target); err != nil {
			return result, fmt.Errorf("install %s at %s: %w", installs[target].Name, target, err)
		}
	}
	return result, unresolved
}

func removeBundledSkill(files fs.FS, skillDir string) error {
	var dirs []string
	err := fs.WalkDir(files, ".", func(path string, entry fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		target := filepath.Join(skillDir, filepath.FromSlash(path))
		if entry.IsDir() {
			dirs = append(dirs, target)
			return nil
		}
		bundled, err := fs.ReadFile(files, path)
		if err != nil {
			return fmt.Errorf("read bundled skill file %s: %w", path, err)
		}
		installed, err := os.ReadFile(target)
		if errors.Is(err, fs.ErrNotExist) || errors.Is(err, syscall.ENOTDIR) || (err == nil && !bytes.Equal(installed, bundled)) {
			return nil
		}
		if err != nil {
			return fmt.Errorf("read installed skill file %s: %w", target, err)
		}
		if err := os.Remove(target); err != nil && !os.IsNotExist(err) {
			return fmt.Errorf("remove skill file %s: %w", target, err)
		}
		return nil
	})
	if err != nil {
		return err
	}
	for _, dir := range slices.Backward(dirs) {
		if entries, err := os.ReadDir(dir); err == nil && len(entries) == 0 {
			if err := os.Remove(dir); err != nil && !os.IsNotExist(err) {
				return fmt.Errorf("remove skill directory %s: %w", dir, err)
			}
		}
	}
	return nil
}
