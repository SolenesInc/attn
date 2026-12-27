package git

import (
	"os"
	"path/filepath"
	"strings"
)

func GetMainRepoFromWorktree(worktreePath string) string {
	gitPath := filepath.Join(worktreePath, ".git")

	info, err := os.Stat(gitPath)
	if err != nil || info.IsDir() {
		return ""
	}

	content, err := os.ReadFile(gitPath)
	if err != nil {
		return ""
	}

	line := strings.TrimSpace(string(content))
	if !strings.HasPrefix(line, "gitdir: ") {
		return ""
	}

	gitdir := strings.TrimPrefix(line, "gitdir: ")

	idx := strings.Index(gitdir, "/.git/worktrees/")
	if idx == -1 {
		return ""
	}

	return gitdir[:idx]
}

func RepositoryWorktrees(worktreePath string) []string {
	mainRepo := GetMainRepoFromWorktree(worktreePath)
	if mainRepo == "" {
		if info, err := os.Stat(filepath.Join(worktreePath, ".git")); err != nil || !info.IsDir() {
			return nil
		}
		mainRepo = worktreePath
	}
	worktrees := []string{mainRepo}
	linked, _ := os.ReadDir(filepath.Join(mainRepo, ".git", "worktrees"))
	for _, entry := range linked {
		content, err := os.ReadFile(filepath.Join(mainRepo, ".git", "worktrees", entry.Name(), "gitdir"))
		if err != nil {
			continue
		}
		worktrees = append(worktrees, strings.TrimSuffix(strings.TrimSpace(string(content)), "/.git"))
	}
	return worktrees
}

func GenerateWorktreePath(mainRepo, branch string) string {
	repoName := filepath.Base(mainRepo)
	safeBranch := strings.ReplaceAll(branch, "/", "-")
	return filepath.Join(filepath.Dir(mainRepo), repoName+"--"+safeBranch)
}

func RepositoryTop(path string) string {
	for dir := filepath.Clean(path); ; dir = filepath.Dir(dir) {
		if marksRepository(filepath.Join(dir, ".git")) {
			return dir
		}
		if filepath.Dir(dir) == dir {
			return ""
		}
	}
}

func marksRepository(gitPath string) bool {
	info, err := os.Stat(gitPath)
	if err != nil || !info.IsDir() {
		return err == nil
	}
	_, err = os.Lstat(filepath.Join(gitPath, "HEAD"))
	return err == nil
}
