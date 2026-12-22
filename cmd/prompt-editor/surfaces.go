package main

import (
	"context"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/catalog"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/surface"
	"github.com/victorarias/attn/internal/viewlang"
)

type surfaceMetric struct {
	Surface string `json:"surface"`
	Name    string `json:"name"`
	Chars   int    `json:"chars"`
	Limit   int    `json:"limit,omitempty"`
}

type surfacesReport struct {
	Base         string          `json:"base,omitempty"`
	Metrics      []surfaceMetric `json:"metrics"`
	ChangedFiles []string        `json:"changed_files,omitempty"`
}

func (e *editor) surfacesReport(ctx context.Context, base string) (surfacesReport, error) {
	cat, err := catalog.Builtin()
	if err != nil {
		return surfacesReport{}, err
	}
	baseLaunch := prompts.Launch{Garden: true, Asks: true, Settings: prompts.HintSettings()}
	toolsLaunch := baseLaunch
	toolsLaunch.AgentTools = true
	chatLaunch := toolsLaunch
	chatLaunch.Chat = true

	maxGroupDoc := 0
	maxGroupName := ""
	for _, g := range cat.Groups {
		if n := utf8.RuneCountInString(strings.TrimSpace(g.Doc)); n > maxGroupDoc {
			maxGroupDoc = n
			maxGroupName = g.Name
		}
	}

	viewRef, err := viewlang.Reference()
	if err != nil {
		return surfacesReport{}, err
	}
	scriptPart, _ := viewRef.Part("script")

	metrics := []surfaceMetric{
		{"internal/prompts", "session/launch (tools, terminal)", utf8.RuneCountInString(toolsLaunch.Instructions()), 0},
		{"internal/prompts", "session/launch (CLI, terminal)", utf8.RuneCountInString(baseLaunch.Instructions()), 0},
		{"internal/prompts", "session/launch (tools, chat)", utf8.RuneCountInString(chatLaunch.Instructions()), 0},
		{"internal/prompts", "shell hints within session/launch (CLI, terminal)", utf8.RuneCountInString(baseLaunch.ShellHints()), 0},
		{"internal/catalog", "MCP server instructions (all settings on)", utf8.RuneCountInString(cat.Instructions(func(string) bool { return true })), 0},
		{"internal/catalog", "attn_record description", utf8.RuneCountInString(cat.RecordDescription()), catalog.MaxUpfrontChars},
		{"internal/catalog", "attn_do description", utf8.RuneCountInString(cat.DoDescription()), catalog.MaxUpfrontChars},
		{"internal/catalog", fmt.Sprintf("longest group doc (%s)", maxGroupName), maxGroupDoc, catalog.MaxGroupDocChars},
		{"internal/modules", "module guide (overview)", utf8.RuneCountInString(modules.Guide()), 0},
		{"internal/modules", "module guide luau", utf8.RuneCountInString(modules.LuauGuide()), 0},
		{"internal/modules", "module guide programs", utf8.RuneCountInString(modules.ProgramsGuide()), 0},
		{"internal/modules", "module guide surface", utf8.RuneCountInString(modules.SurfaceGuide() + "\n" + surface.Reference()), 0},
		{"internal/modules", "module guide types", utf8.RuneCountInString(modules.Types()), 0},
		{"internal/surface", "surface guide", utf8.RuneCountInString(surface.Guide()), 0},
		{"internal/viewlang", "view guide", utf8.RuneCountInString(viewRef.Guide), 0},
		{"internal/viewlang", "view guide script", utf8.RuneCountInString(scriptPart), 0},
	}

	report := surfacesReport{Base: base, Metrics: metrics}
	if base != "" {
		changed, err := changedPromptSurfaceFiles(ctx, e.repo, base)
		if err != nil {
			return surfacesReport{}, err
		}
		report.ChangedFiles = changed
	}
	return report, nil
}

func isPromptSurfaceFile(path string) bool {
	if strings.HasPrefix(path, "internal/prompts/") && !strings.HasSuffix(path, "_test.go") {
		return true
	}
	if strings.HasPrefix(path, "internal/catalog/content/") && strings.HasSuffix(path, ".yaml") {
		return true
	}
	if strings.HasPrefix(path, "internal/modules/") && (strings.HasSuffix(path, ".md") || strings.HasSuffix(path, ".d.luau")) {
		return true
	}
	if strings.HasPrefix(path, "internal/surface/catalog/") || path == "internal/surface/reference.md" || path == "internal/surface/guide.md" {
		return true
	}
	if path == "internal/viewlang/reference.md" || strings.HasPrefix(path, "internal/viewlang/catalog/") {
		return true
	}
	return false
}

func changedPromptSurfaceFiles(ctx context.Context, repo, base string) ([]string, error) {
	mergeBaseCmd := exec.CommandContext(ctx, "git", "merge-base", "HEAD", base)
	mergeBaseCmd.Dir = repo
	mbOut, err := mergeBaseCmd.Output()
	ref := base
	if err == nil {
		ref = strings.TrimSpace(string(mbOut))
	}
	seen := map[string]bool{}
	for _, args := range [][]string{
		{"diff", "--name-only", ref},
		{"ls-files", "--others", "--exclude-standard"},
	} {
		cmd := exec.CommandContext(ctx, "git", args...)
		cmd.Dir = repo
		out, err := cmd.Output()
		if err != nil {
			return nil, fmt.Errorf("git %s: %w", strings.Join(args, " "), err)
		}
		for _, line := range strings.Split(strings.TrimSpace(string(out)), "\n") {
			line = filepath.ToSlash(strings.TrimSpace(line))
			if line != "" && isPromptSurfaceFile(line) {
				if _, statErr := os.Stat(filepath.Join(repo, line)); statErr == nil || args[0] == "diff" {
					seen[line] = true
				}
			}
		}
	}
	files := make([]string, 0, len(seen))
	for f := range seen {
		files = append(files, f)
	}
	slices.Sort(files)
	return files, nil
}

func printSurfacesReport(w io.Writer, r surfacesReport) {
	fmt.Fprintln(w, "Agent-facing prompt surfaces:")
	for _, m := range r.Metrics {
		if m.Limit > 0 {
			fmt.Fprintf(w, "  %-18s %-42s %6d / %d chars\n", m.Surface, m.Name, m.Chars, m.Limit)
		} else {
			fmt.Fprintf(w, "  %-18s %-42s %6d chars\n", m.Surface, m.Name, m.Chars)
		}
	}
	if r.Base != "" {
		fmt.Fprintf(w, "\nChanged prompt-surface files vs %s (%d):\n", r.Base, len(r.ChangedFiles))
		for _, f := range r.ChangedFiles {
			fmt.Fprintf(w, "  %s\n", f)
		}
	}
}
