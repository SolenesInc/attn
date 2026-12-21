package plugins

import (
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/viewlang"
	"github.com/victorarias/attn/internal/views"
)

type ViewDeclaration struct {
	Name string `toml:"name" json:"name"`
	Path string `toml:"path" json:"path"`
}

type ModuleDeclaration struct {
	Name string `toml:"name" json:"name"`
	Path string `toml:"path" json:"path"`
}

type MCPServerDeclaration struct {
	Name        string            `toml:"name" json:"name"`
	Description string            `toml:"description" json:"description,omitempty"`
	URL         string            `toml:"url" json:"url,omitempty"`
	Headers     map[string]string `toml:"headers" json:"headers,omitempty"`
	Command     string            `toml:"command" json:"command,omitempty"`
	Args        []string          `toml:"args" json:"args,omitempty"`
	Env         map[string]string `toml:"env" json:"env,omitempty"`
}

type BundledSkill struct {
	Plugin string
	Name   string
	Dir    string
}

var (
	mcpServerNamePattern = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$`) })
	envVarNamePattern    = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_]*$`) })
	httpHeaderPattern    = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile(`^[!#$%&'*+\-.^_` + "`" + `|~0-9A-Za-z]+$`) })
	reservedSkillNames   = sync.OnceValue(func() map[string]bool {
		names := map[string]bool{"attn": true}
		for _, skill := range prompts.WorkflowSkills() {
			names[skill.Name] = true
		}
		return names
	})
)

func (m Manifest) HasProcess() bool {
	return m.Plugin.Kind != "" && m.Plugin.Path != ""
}

func (m Manifest) DeclaredSurfaces() []string {
	var surfaces []string
	if len(m.MCPServers) > 0 {
		surfaces = append(surfaces, "mcp")
	}
	if len(m.Skills) > 0 {
		surfaces = append(surfaces, "skills")
	}
	if len(m.Views) > 0 {
		surfaces = append(surfaces, "views")
	}
	if len(m.Modules) > 0 {
		surfaces = append(surfaces, "modules")
	}
	return surfaces
}

func (m Manifest) ViewFiles(name string) (views.Files, error) {
	for _, decl := range m.Views {
		if decl.Name == name {
			return readDeclaredViewFiles(m.Dir, decl)
		}
	}
	return nil, fmt.Errorf("plugin %q declares no view %q", m.Name, name)
}

func (m Manifest) ModuleFiles(name string) (modules.Files, error) {
	source, err := m.ModuleSource(name)
	if err != nil {
		return nil, err
	}
	return source.Files, nil
}

func (m Manifest) ModuleSource(name string) (modules.PluginModule, error) {
	for _, decl := range m.Modules {
		if decl.Name == name {
			files, executables, err := readDeclaredModuleFiles(m.Dir, decl)
			if err != nil {
				return modules.PluginModule{}, err
			}
			return modules.PluginModule{
				Plugin:      m.Name,
				Files:       files,
				Executables: executables,
			}, nil
		}
	}
	return modules.PluginModule{}, fmt.Errorf("plugin %q declares no module %q", m.Name, name)
}

func (m Manifest) BundledSkills() ([]BundledSkill, error) {
	return collectManifestSkills(m.Dir, m.Name, m.Skills)
}

func (m Manifest) ResolvedMCPCommand(decl MCPServerDeclaration) string {
	command := strings.TrimSpace(decl.Command)
	if command == "" || filepath.IsAbs(command) || !containsPathSeparator(command) {
		return command
	}
	return filepath.Clean(filepath.Join(m.Dir, command))
}

func validateDeclarative(manifest *Manifest) error {
	if err := validateDeclaredViews(manifest); err != nil {
		return err
	}
	if err := validateDeclaredModules(manifest); err != nil {
		return err
	}
	if err := validateDeclaredSkills(manifest); err != nil {
		return err
	}
	return validateDeclaredMCPServers(manifest)
}

func validateDeclaredModules(manifest *Manifest) error {
	seen := make(map[string]bool, len(manifest.Modules))
	for i := range manifest.Modules {
		m := &manifest.Modules[i]
		m.Name = strings.TrimSpace(m.Name)
		m.Path = strings.TrimSpace(m.Path)
		if !modules.ValidName(m.Name) {
			return fmt.Errorf("modules[%d].name %q is not a valid module name", i, m.Name)
		}
		if m.Name == modules.ReservedName {
			return fmt.Errorf("modules[%d].name %q is reserved", i, m.Name)
		}
		if seen[m.Name] {
			return fmt.Errorf("modules[%d].name %q is duplicated", i, m.Name)
		}
		seen[m.Name] = true
		if m.Path == "" {
			return fmt.Errorf("modules[%d].path is required", i)
		}
		if _, _, err := readDeclaredModuleFiles(manifest.Dir, *m); err != nil {
			return fmt.Errorf("modules[%d] (%s): %w", i, m.Name, err)
		}
	}
	return nil
}

func readDeclaredModuleFiles(pluginDir string, decl ModuleDeclaration) (modules.Files, map[string]bool, error) {
	target, rootReal, err := resolveWithinPluginDir(pluginDir, decl.Path)
	if err != nil {
		return nil, nil, fmt.Errorf("path %q: %w", decl.Path, err)
	}
	info, err := os.Stat(target)
	if err != nil {
		return nil, nil, fmt.Errorf("path %q: %w", decl.Path, err)
	}
	if !info.IsDir() {
		return nil, nil, fmt.Errorf("path %q must be a directory containing %s", decl.Path, modules.ManifestName)
	}
	manifestFile := filepath.Join(target, modules.ManifestName)
	manifestReal, err := ensureResolvedWithin(rootReal, manifestFile)
	if err != nil {
		return nil, nil, fmt.Errorf("path %q: %s: %w", decl.Path, modules.ManifestName, err)
	}
	manifestInfo, err := os.Stat(manifestReal)
	if err != nil {
		return nil, nil, fmt.Errorf("path %q: %s: %w", decl.Path, modules.ManifestName, err)
	}
	if !manifestInfo.Mode().IsRegular() {
		return nil, nil, fmt.Errorf("path %q: %s must be a regular file", decl.Path, modules.ManifestName)
	}
	files := modules.Files{}
	executables := map[string]bool{}
	totalBytes := 0
	err = filepath.WalkDir(target, func(current string, entry fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		rel, err := filepath.Rel(target, current)
		if err != nil {
			return err
		}
		if rel == "." {
			return nil
		}
		if strings.HasPrefix(entry.Name(), ".") && entry.Name() != ".luaurc" {
			if entry.IsDir() {
				return filepath.SkipDir
			}
			return nil
		}
		resolved, err := ensureResolvedWithin(rootReal, current)
		if err != nil {
			return fmt.Errorf("%s: %w", rel, err)
		}
		if entry.Type()&os.ModeSymlink != 0 {
			stat, err := os.Stat(resolved)
			if err != nil {
				return fmt.Errorf("%s: %w", rel, err)
			}
			if stat.IsDir() {
				return fmt.Errorf("%s: symlinked directories are not supported inside plugin modules", rel)
			}
		}
		if entry.IsDir() {
			return nil
		}
		stat, err := os.Stat(resolved)
		if err != nil {
			return fmt.Errorf("%s: %w", rel, err)
		}
		if !stat.Mode().IsRegular() {
			return fmt.Errorf("%s: unsupported file type", rel)
		}
		data, err := readFileBounded(resolved, views.MaxBytes-totalBytes)
		if err != nil {
			return fmt.Errorf("%s: %w", rel, err)
		}
		totalBytes += len(data)
		if totalBytes > views.MaxBytes {
			return fmt.Errorf("module files exceed %d bytes", views.MaxBytes)
		}
		slash := filepath.ToSlash(rel)
		files[slash] = data
		if stat.Mode().Perm()&0o111 != 0 {
			executables[slash] = true
		}
		return nil
	})
	if err != nil {
		return nil, nil, err
	}
	if _, err := modules.ParseManifest(decl.Name, files); err != nil {
		return nil, nil, err
	}
	return files, executables, nil
}

func validateDeclaredViews(manifest *Manifest) error {
	seen := make(map[string]bool, len(manifest.Views))
	for i := range manifest.Views {
		v := &manifest.Views[i]
		v.Name = strings.TrimSpace(v.Name)
		v.Path = strings.TrimSpace(v.Path)
		if err := views.CheckName(v.Name); err != nil {
			return fmt.Errorf("views[%d].name: %w", i, err)
		}
		if seen[v.Name] {
			return fmt.Errorf("views[%d].name %q is duplicated", i, v.Name)
		}
		seen[v.Name] = true
		if v.Path == "" {
			return fmt.Errorf("views[%d].path is required", i)
		}
		if _, err := readDeclaredViewFiles(manifest.Dir, *v); err != nil {
			return fmt.Errorf("views[%d] (%s): %w", i, v.Name, err)
		}
	}
	return nil
}

func readDeclaredViewFiles(pluginDir string, decl ViewDeclaration) (views.Files, error) {
	target, rootReal, err := resolveWithinPluginDir(pluginDir, decl.Path)
	if err != nil {
		return nil, fmt.Errorf("path %q: %w", decl.Path, err)
	}
	info, err := os.Stat(target)
	if err != nil {
		return nil, fmt.Errorf("path %q: %w", decl.Path, err)
	}
	files := views.Files{}
	totalBytes := 0
	var viewContent []byte
	if info.IsDir() {
		viewFile := filepath.Join(target, views.ViewFile)
		viewReal, err := ensureResolvedWithin(rootReal, viewFile)
		if err != nil {
			return nil, fmt.Errorf("path %q: %s: %w", decl.Path, views.ViewFile, err)
		}
		viewInfo, err := os.Stat(viewReal)
		if err != nil {
			return nil, fmt.Errorf("path %q: %s: %w", decl.Path, views.ViewFile, err)
		}
		if !viewInfo.Mode().IsRegular() {
			return nil, fmt.Errorf("path %q: %s must be a regular file", decl.Path, views.ViewFile)
		}
		err = filepath.WalkDir(target, func(current string, entry fs.DirEntry, walkErr error) error {
			if walkErr != nil {
				return walkErr
			}
			rel, err := filepath.Rel(target, current)
			if err != nil {
				return err
			}
			if rel == "." {
				return nil
			}
			if strings.HasPrefix(entry.Name(), ".") {
				if entry.IsDir() {
					return filepath.SkipDir
				}
				return nil
			}
			resolved, err := ensureResolvedWithin(rootReal, current)
			if err != nil {
				return fmt.Errorf("%s: %w", rel, err)
			}
			if entry.Type()&os.ModeSymlink != 0 {
				stat, err := os.Stat(resolved)
				if err != nil {
					return fmt.Errorf("%s: %w", rel, err)
				}
				if stat.IsDir() {
					return fmt.Errorf("%s: symlinked directories are not supported inside plugin views", rel)
				}
			}
			if entry.IsDir() {
				return nil
			}
			stat, err := os.Stat(resolved)
			if err != nil {
				return fmt.Errorf("%s: %w", rel, err)
			}
			if !stat.Mode().IsRegular() {
				return fmt.Errorf("%s: unsupported file type", rel)
			}
			data, err := readFileBounded(resolved, views.MaxBytes-totalBytes)
			if err != nil {
				return fmt.Errorf("%s: %w", rel, err)
			}
			totalBytes += len(data)
			if totalBytes > views.MaxBytes {
				return fmt.Errorf("view files exceed %d bytes", views.MaxBytes)
			}
			files[filepath.ToSlash(rel)] = data
			return nil
		})
		if err != nil {
			return nil, err
		}
		viewContent = files[views.ViewFile]
	} else {
		if !info.Mode().IsRegular() {
			return nil, fmt.Errorf("path %q must be a regular file or directory", decl.Path)
		}
		if !strings.EqualFold(filepath.Ext(target), ".md") {
			return nil, fmt.Errorf("path %q must be a .md file or directory containing %s", decl.Path, views.ViewFile)
		}
		data, err := readFileBounded(target, views.MaxBytes)
		if err != nil {
			return nil, fmt.Errorf("path %q: %w", decl.Path, err)
		}
		if len(data) > views.MaxBytes {
			return nil, fmt.Errorf("view file exceeds %d bytes", views.MaxBytes)
		}
		viewContent = data
		files[views.ViewFile] = data
	}

	if !viewlang.IsView(string(viewContent)) {
		return nil, fmt.Errorf("path %q is not a view: it opens no part of the view language", decl.Path)
	}
	checked := viewlang.Check(string(viewContent), viewlang.Folder{Scripts: func(file string) ([]byte, error) {
		content, ok := files[filepath.ToSlash(filepath.Clean(file))]
		if !ok {
			return nil, fs.ErrNotExist
		}
		return content, nil
	}})
	if len(checked.Problems) > 0 {
		first := checked.Problems[0]
		return nil, fmt.Errorf("view has %d problem(s), first at line %d: %s %s", len(checked.Problems), first.Line, first.Text, first.Fix)
	}
	return files, nil
}

func validateDeclaredSkills(manifest *Manifest) error {
	seenDirs := make(map[string]bool, len(manifest.Skills))
	for i := range manifest.Skills {
		manifest.Skills[i] = strings.TrimSpace(manifest.Skills[i])
		if manifest.Skills[i] == "" {
			return fmt.Errorf("skills[%d] must not be empty", i)
		}
		clean := filepath.Clean(manifest.Skills[i])
		if seenDirs[clean] {
			return fmt.Errorf("skills[%d] %q is duplicated", i, manifest.Skills[i])
		}
		seenDirs[clean] = true
	}
	if len(manifest.Skills) == 0 {
		return nil
	}
	_, err := collectManifestSkills(manifest.Dir, manifest.Name, manifest.Skills)
	return err
}

func collectManifestSkills(pluginDir, pluginName string, skillDirs []string) ([]BundledSkill, error) {
	if len(skillDirs) == 0 {
		return nil, nil
	}
	seenSkills := map[string]bool{}
	var collected []BundledSkill
	for i, rel := range skillDirs {
		target, rootReal, err := resolveWithinPluginDir(pluginDir, rel)
		if err != nil {
			return nil, fmt.Errorf("skills[%d] %q: %w", i, rel, err)
		}
		info, err := os.Stat(target)
		if err != nil {
			return nil, fmt.Errorf("skills[%d] %q: %w", i, rel, err)
		}
		if !info.IsDir() {
			return nil, fmt.Errorf("skills[%d] %q must be a directory", i, rel)
		}
		entries, err := os.ReadDir(target)
		if err != nil {
			return nil, fmt.Errorf("skills[%d] %q: %w", i, rel, err)
		}
		foundInDir := 0
		for _, entry := range entries {
			name := entry.Name()
			if strings.HasPrefix(name, ".") {
				continue
			}
			skillDir := filepath.Join(target, name)
			resolvedDir, err := ensureResolvedWithin(rootReal, skillDir)
			if err != nil {
				return nil, fmt.Errorf("skills[%d] %q/%s: %w", i, rel, name, err)
			}
			stat, err := os.Stat(resolvedDir)
			if err != nil {
				return nil, fmt.Errorf("skills[%d] %q/%s: %w", i, rel, name, err)
			}
			if !stat.IsDir() {
				continue
			}
			skillFile := filepath.Join(skillDir, "SKILL.md")
			resolvedSkillFile, err := ensureResolvedWithin(rootReal, skillFile)
			if err != nil {
				if errors.Is(err, fs.ErrNotExist) {
					continue
				}
				return nil, fmt.Errorf("skills[%d] %q/%s/SKILL.md: %w", i, rel, name, err)
			}
			skillFileInfo, err := os.Stat(resolvedSkillFile)
			if err != nil || !skillFileInfo.Mode().IsRegular() {
				return nil, fmt.Errorf("skills[%d] %q/%s/SKILL.md must be a regular file", i, rel, name)
			}
			if !validInstallName(name) {
				return nil, fmt.Errorf("skills[%d] skill name %q is invalid", i, name)
			}
			if reservedSkillNames()[name] {
				return nil, fmt.Errorf("skills[%d] skill name %q is reserved by attn", i, name)
			}
			if seenSkills[name] {
				return nil, fmt.Errorf("skills[%d] skill %q is duplicated", i, name)
			}
			if err := validateSkillTreeWithin(rootReal, skillDir); err != nil {
				return nil, fmt.Errorf("skills[%d] %q/%s: %w", i, rel, name, err)
			}
			seenSkills[name] = true
			foundInDir++
			collected = append(collected, BundledSkill{Plugin: pluginName, Name: name, Dir: skillDir})
		}
		if foundInDir == 0 {
			return nil, fmt.Errorf("skills[%d] %q contains no skill directory with SKILL.md", i, rel)
		}
	}
	sort.Slice(collected, func(i, j int) bool { return collected[i].Name < collected[j].Name })
	return collected, nil
}

func validateSkillTreeWithin(rootReal, skillDir string) error {
	return filepath.WalkDir(skillDir, func(current string, entry fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		rel, err := filepath.Rel(skillDir, current)
		if err != nil {
			return err
		}
		if rel != "." && strings.HasPrefix(entry.Name(), ".") {
			if entry.IsDir() {
				return filepath.SkipDir
			}
			return nil
		}
		resolved, err := ensureResolvedWithin(rootReal, current)
		if err != nil {
			return fmt.Errorf("%s: %w", rel, err)
		}
		stat, err := os.Stat(resolved)
		if err != nil {
			return fmt.Errorf("%s: %w", rel, err)
		}
		if entry.Type()&os.ModeSymlink != 0 {
			return fmt.Errorf("%s: symlinks are not supported inside plugin skills", rel)
		}
		if !stat.IsDir() && !stat.Mode().IsRegular() {
			return fmt.Errorf("%s: unsupported file type", rel)
		}
		return nil
	})
}

func validateDeclaredMCPServers(manifest *Manifest) error {
	seen := make(map[string]bool, len(manifest.MCPServers))
	for i := range manifest.MCPServers {
		s := &manifest.MCPServers[i]
		s.Name = strings.TrimSpace(s.Name)
		s.Description = strings.TrimSpace(s.Description)
		s.URL = strings.TrimSpace(s.URL)
		s.Command = strings.TrimSpace(s.Command)
		if !mcpServerNamePattern().MatchString(s.Name) {
			return fmt.Errorf("mcp_servers[%d].name %q must use letters, digits, hyphens, or underscores", i, s.Name)
		}
		if strings.EqualFold(s.Name, "attn") {
			return fmt.Errorf("mcp_servers[%d].name %q is reserved by attn", i, s.Name)
		}
		lower := strings.ToLower(s.Name)
		if seen[lower] {
			return fmt.Errorf("mcp_servers[%d].name %q is duplicated", i, s.Name)
		}
		seen[lower] = true
		if strings.ContainsAny(s.Description, "\r\n\x00") {
			return fmt.Errorf("mcp_servers[%d].description must be a single line", i)
		}
		hasURL := s.URL != ""
		hasCommand := s.Command != ""
		if hasURL && hasCommand {
			return fmt.Errorf("mcp_servers[%d] (%s) cannot set both url and command", i, s.Name)
		}
		if !hasURL && !hasCommand {
			return fmt.Errorf("mcp_servers[%d] (%s) must set either url or command", i, s.Name)
		}
		if hasURL {
			if err := validateHTTPMCPServer(i, s); err != nil {
				return err
			}
		} else {
			if err := validateStdioMCPServer(i, manifest.Dir, s); err != nil {
				return err
			}
		}
	}
	return nil
}

func validateHTTPMCPServer(index int, s *MCPServerDeclaration) error {
	parsed, err := url.Parse(s.URL)
	if err != nil || (parsed.Scheme != "http" && parsed.Scheme != "https") || parsed.Host == "" {
		return fmt.Errorf("mcp_servers[%d] (%s) url %q must be a valid http or https URL", index, s.Name, s.URL)
	}
	if len(s.Args) > 0 || len(s.Env) > 0 {
		return fmt.Errorf("mcp_servers[%d] (%s) HTTP server cannot set args or env", index, s.Name)
	}
	for header, value := range s.Headers {
		if !httpHeaderPattern().MatchString(header) {
			return fmt.Errorf("mcp_servers[%d] (%s) header name %q is invalid", index, s.Name, header)
		}
		if strings.ContainsAny(value, "\r\n\x00") {
			return fmt.Errorf("mcp_servers[%d] (%s) header %q contains invalid control characters", index, s.Name, header)
		}
		if err := validateEnvTemplate(value); err != nil {
			return fmt.Errorf("mcp_servers[%d] (%s) header %q: %w", index, s.Name, header, err)
		}
	}
	return nil
}

func validateStdioMCPServer(index int, pluginDir string, s *MCPServerDeclaration) error {
	if strings.ContainsAny(s.Command, "\r\n\x00") {
		return fmt.Errorf("mcp_servers[%d] (%s) command contains invalid control characters", index, s.Name)
	}
	if len(s.Headers) > 0 {
		return fmt.Errorf("mcp_servers[%d] (%s) stdio server cannot set headers", index, s.Name)
	}
	if !filepath.IsAbs(s.Command) && containsPathSeparator(s.Command) {
		target, _, err := resolveWithinPluginDir(pluginDir, s.Command)
		if err != nil {
			return fmt.Errorf("mcp_servers[%d] (%s) command %q: %w", index, s.Name, s.Command, err)
		}
		info, err := os.Stat(target)
		if err != nil {
			return fmt.Errorf("mcp_servers[%d] (%s) command %q: %w", index, s.Name, s.Command, err)
		}
		if !info.Mode().IsRegular() {
			return fmt.Errorf("mcp_servers[%d] (%s) command %q must be a regular file", index, s.Name, s.Command)
		}
		if info.Mode().Perm()&0o111 == 0 {
			return fmt.Errorf("mcp_servers[%d] (%s) command %q must be executable", index, s.Name, s.Command)
		}
	}
	for argIndex, arg := range s.Args {
		if strings.ContainsRune(arg, '\x00') {
			return fmt.Errorf("mcp_servers[%d] (%s) args[%d] contains a null byte", index, s.Name, argIndex)
		}
	}
	keys := make([]string, 0, len(s.Env))
	for k := range s.Env {
		keys = append(keys, k)
	}
	slices.Sort(keys)
	for _, key := range keys {
		if !envVarNamePattern().MatchString(key) {
			return fmt.Errorf("mcp_servers[%d] (%s) env key %q must be a valid variable name", index, s.Name, key)
		}
		value := s.Env[key]
		if strings.ContainsRune(value, '\x00') {
			return fmt.Errorf("mcp_servers[%d] (%s) env %q contains a null byte", index, s.Name, key)
		}
		if err := validateEnvTemplate(value); err != nil {
			return fmt.Errorf("mcp_servers[%d] (%s) env %q: %w", index, s.Name, key, err)
		}
	}
	return nil
}

func validateEnvTemplate(value string) error {
	for rest := value; ; {
		start := strings.Index(rest, "${")
		if start < 0 {
			return nil
		}
		rest = rest[start+2:]
		end := strings.IndexByte(rest, '}')
		if end < 0 {
			return errors.New("unclosed ${...} environment variable reference")
		}
		name := rest[:end]
		if !envVarNamePattern().MatchString(name) {
			return fmt.Errorf("invalid environment variable reference %q", "${"+name+"}")
		}
		rest = rest[end+1:]
	}
}

func resolveWithinPluginDir(pluginDir, relPath string) (resolved, rootReal string, err error) {
	if filepath.IsAbs(relPath) {
		return "", "", errors.New("must be relative to the plugin directory")
	}
	cleaned := filepath.Clean(filepath.Join(pluginDir, relPath))
	if !pathWithinDir(pluginDir, cleaned) {
		return "", "", errors.New("must stay within the plugin directory")
	}
	rootReal, err = filepath.EvalSymlinks(pluginDir)
	if err != nil {
		return "", "", err
	}
	resolved, err = ensureResolvedWithin(rootReal, cleaned)
	if err != nil {
		return "", "", err
	}
	return resolved, rootReal, nil
}

func ensureResolvedWithin(rootReal, target string) (string, error) {
	targetReal, err := filepath.EvalSymlinks(target)
	if err != nil {
		return "", err
	}
	if !pathWithinDir(rootReal, targetReal) {
		return "", errors.New("must stay within the plugin directory")
	}
	return targetReal, nil
}

func readFileBounded(path string, limit int) ([]byte, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	return io.ReadAll(io.LimitReader(file, int64(limit)+1))
}

func containsPathSeparator(value string) bool {
	return strings.ContainsRune(value, '/') || strings.ContainsRune(value, filepath.Separator)
}
