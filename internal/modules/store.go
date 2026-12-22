package modules

import (
	"bytes"
	"crypto/sha256"
	"embed"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path"
	"path/filepath"
	"slices"
	"sort"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"
)

const CheckerName = "attn-module-check"

type Files map[string][]byte

func (f Files) Has(name string) bool {
	_, ok := f[name]
	return ok
}

func (f Files) HasScripts() bool {
	for name := range f {
		if strings.HasSuffix(name, ".luau") {
			return true
		}
	}
	return false
}

// Wire holds the files an app needs to run the module's screens: the manifest and the scripts.
func (f Files) Wire() map[string]string {
	wire := map[string]string{}
	for name, content := range f {
		base := path.Base(name)
		if name == ManifestName || strings.HasSuffix(base, ".luau") || base == ".luaurc" {
			wire[name] = string(content)
		}
	}
	return wire
}

//go:embed builtin
var builtInFiles embed.FS

func BuiltIns() []string {
	entries, _ := fs.ReadDir(builtInFiles, "builtin")
	var names []string
	for _, entry := range entries {
		if entry.IsDir() {
			names = append(names, entry.Name())
		}
	}
	return names
}

func BuiltIn(name string) bool { return slices.Contains(BuiltIns(), name) }

func Shipped(name string) (Files, bool) {
	if !BuiltIn(name) {
		return nil, false
	}
	root := path.Join("builtin", name)
	files := Files{}
	err := fs.WalkDir(builtInFiles, root, func(at string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() {
			return err
		}
		content, err := builtInFiles.ReadFile(at)
		files[strings.TrimPrefix(at, root+"/")] = content
		return err
	})
	return files, err == nil
}

type Version struct {
	Number    int       `json:"version"`
	Previous  int       `json:"previous"`
	AppliedAt time.Time `json:"applied_at"`
}

type history struct {
	Running  int       `json:"running"`
	Versions []Version `json:"versions"`
}

func (h history) version(number int) (Version, bool) {
	for _, v := range h.Versions {
		if v.Number == number {
			return v, true
		}
	}
	return Version{}, false
}

func (h history) newest() int {
	newest := 0
	for _, v := range h.Versions {
		newest = max(newest, v.Number)
	}
	return newest
}

type Module struct {
	Name     string
	BuiltIn  bool
	Plugin   string
	Folder   string
	Running  int
	Versions []Version
	Changed  bool
}

func (m Module) Runs() bool { return m.Running > 0 || m.BuiltIn || m.Plugin != "" }

type PluginModule struct {
	Plugin      string
	Files       Files
	Executables map[string]bool
}

type Source struct {
	Name     string
	Plugin   string
	Version  int
	Manifest Manifest
	Files    Files
}

// Check runs the script checker over a module's folder and refuses it with the reason.
type Check func(dir string, manifest Manifest) error

// Store keeps each profile's modules: the folder a person or agent edits at
// <root>/<profile>/<name>/, and a numbered copy of each applied version at
// <root>/<profile>/.versions/<name>/<n>/, beside versions.json naming the one that runs.
type Store struct {
	root          string
	mu            sync.Mutex
	pluginModules map[string]PluginModule
	pluginGate    func() error
	gates         map[string]func() error
}

func NewStore(root string) *Store { return &Store{root: root} }

func (s *Store) SetPluginModuleGate(refuse func() error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.pluginGate = refuse
}

func (s *Store) SetBuiltInGate(name string, refuse func() error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.gates == nil {
		s.gates = map[string]func() error{}
	}
	s.gates[name] = refuse
}

func (s *Store) BuiltInRefusal(name string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.builtInRefusal(name)
}

func (s *Store) builtInRefusal(name string) error {
	if !BuiltIn(name) || s.gates == nil {
		return nil
	}
	gate := s.gates[name]
	if gate == nil {
		return nil
	}
	return gate()
}

func (s *Store) access(name string) error {
	if err := knownName(name); err != nil {
		return err
	}
	return s.builtInRefusal(name)
}

func (s *Store) SetPluginModules(provided map[string]PluginModule) {
	cloned := make(map[string]PluginModule, len(provided))
	for name, entry := range provided {
		files := make(Files, len(entry.Files))
		for k, v := range entry.Files {
			files[k] = slices.Clone(v)
		}
		cloned[name] = PluginModule{
			Plugin:      entry.Plugin,
			Files:       files,
			Executables: maps.Clone(entry.Executables),
		}
	}
	s.mu.Lock()
	s.pluginModules = cloned
	s.mu.Unlock()
}

func (s *Store) PluginModuleNames() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return slices.Sorted(maps.Keys(s.pluginModules))
}

func (s *Store) builtInsLocked() []string {
	var names []string
	for _, name := range BuiltIns() {
		if s.builtInRefusal(name) != nil {
			continue
		}
		names = append(names, name)
	}
	return names
}

func (s *Store) isBuiltInLocked(name string) bool {
	return BuiltIn(name) && s.builtInRefusal(name) == nil
}

func (s *Store) pluginModuleLocked(name string) (PluginModule, bool) {
	if BuiltIn(name) || s.pluginGate != nil && s.pluginGate() != nil {
		return PluginModule{}, false
	}
	entry, ok := s.pluginModules[name]
	return entry, ok
}

func (s *Store) isShippedLocked(name string) bool {
	if s.isBuiltInLocked(name) {
		return true
	}
	_, ok := s.pluginModuleLocked(name)
	return ok
}

func (s *Store) Folder(profile, name string) string { return filepath.Join(s.root, profile, name) }

func (s *Store) versions(profile, name string) string {
	return filepath.Join(s.root, profile, ".versions", name)
}

// VersionFolder holds an applied version's files.
func (s *Store) VersionFolder(profile, name string, version int) string {
	return filepath.Join(s.versions(profile, name), strconv.Itoa(version))
}

// DataFolder holds the module's saved data, one JSON file per top-level name.
func (s *Store) DataFolder(profile, name string) string {
	return filepath.Join(s.root, profile, ".data", name)
}

// FilesFolder is where the module's programs keep their own files, such as a session or a cache,
// across versions and restarts. A program finds it in ATTN_MODULE_FILES.
func (s *Store) FilesFolder(profile, name string) string {
	return filepath.Join(s.root, profile, ".files", name)
}

// PastedPicture is where a picture the person pasted into a field of the module's screen lands in
// its files folder, by the picture's id.
func PastedPicture(id string) string { return path.Join("pasted", id+".png") }

// RunFolder is a fresh copy of a version's files for one program to run in, so what the program
// writes beside itself never changes the version.
func (s *Store) RunFolder(profile, name, program string, version int, files Files) (string, error) {
	dir := filepath.Join(s.runFolders(profile, name), program)
	if err := os.RemoveAll(dir); err != nil {
		return "", err
	}
	syscall.ForkLock.RLock()
	err := writeFolder(dir, files)
	syscall.ForkLock.RUnlock()
	if err != nil {
		return "", err
	}
	if version > 0 {
		return dir, copyExecutable(s.VersionFolder(profile, name, version), dir, files)
	}
	s.mu.Lock()
	pm, ok := s.pluginModuleLocked(name)
	executables := maps.Clone(pm.Executables)
	s.mu.Unlock()
	if ok {
		return dir, applyExecutables(dir, executables)
	}
	return dir, nil
}

func (s *Store) runFolders(profile, name string) string {
	return filepath.Join(s.root, profile, ".run", name)
}

// ProcessRecords holds a record of each program process the home runs, so the next home ends them.
func (s *Store) ProcessRecords() string { return filepath.Join(s.root, ".processes") }

// ProgramLogs holds each program's stderr.
func (s *Store) ProgramLogs() string { return filepath.Join(s.root, ".logs") }

func (s *Store) List(profile string) ([]Module, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	names := s.builtInsLocked()
	for name := range s.pluginModules {
		if _, shown := s.pluginModuleLocked(name); shown {
			names = append(names, name)
		}
	}
	for _, dir := range []string{filepath.Join(s.root, profile), filepath.Join(s.root, profile, ".versions")} {
		entries, err := os.ReadDir(dir)
		if err != nil && !errors.Is(err, fs.ErrNotExist) {
			return nil, err
		}
		for _, entry := range entries {
			if entry.IsDir() && ValidName(entry.Name()) && !slices.Contains(names, entry.Name()) {
				names = append(names, entry.Name())
			}
		}
	}
	sort.Strings(names)
	modules := make([]Module, 0, len(names))
	for _, name := range names {
		if s.builtInRefusal(name) != nil {
			continue
		}
		module, err := s.module(profile, name)
		if refusal, ok := AsRefusal(err); ok && refusal.Code == CodeNotFound {
			continue
		}
		if err != nil {
			return nil, err
		}
		modules = append(modules, module)
	}
	return modules, nil
}

func (s *Store) Get(profile, name string) (Module, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return Module{}, err
	}
	return s.module(profile, name)
}

func (s *Store) module(profile, name string) (Module, error) {
	h, err := s.history(profile, name)
	if err != nil {
		return Module{}, err
	}
	m := Module{Name: name, BuiltIn: s.isBuiltInLocked(name), Running: h.Running, Versions: h.Versions}
	if pm, ok := s.pluginModuleLocked(name); ok {
		m.Plugin = pm.Plugin
	}
	folder := s.Folder(profile, name)
	if info, err := os.Stat(folder); err == nil && info.IsDir() {
		m.Folder = folder
	}
	if m.Folder == "" && !m.Runs() && len(h.Versions) == 0 {
		return Module{}, notFound(name)
	}
	if m.Folder != "" {
		running, err := s.runningFiles(profile, name, h.Running)
		if err != nil {
			return Module{}, err
		}
		edited, err := readFolder(m.Folder)
		m.Changed = err != nil || !same(edited, running)
	}
	return m, nil
}

func knownName(name string) error {
	if !ValidName(name) {
		return notFound(name)
	}
	return nil
}

func notFound(name string) *Refusal {
	return refused(CodeNotFound, "this profile has no module %s", name)
}

// Running is the version of the module that runs, with its files.
func (s *Store) Running(profile, name string) (Source, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return Source{}, err
	}
	return s.running(profile, name)
}

func (s *Store) running(profile, name string) (Source, error) {
	h, err := s.history(profile, name)
	if err != nil {
		return Source{}, err
	}
	if h.Running == 0 && !s.isShippedLocked(name) {
		return Source{}, notFound(name)
	}
	files, err := s.runningFiles(profile, name, h.Running)
	if err != nil {
		return Source{}, err
	}
	manifest, err := ParseManifest(name, files)
	if err != nil {
		return Source{}, err
	}
	plugin := ""
	if h.Running == 0 {
		if pm, ok := s.pluginModuleLocked(name); ok {
			plugin = pm.Plugin
		}
	}
	return Source{Name: name, Plugin: plugin, Version: h.Running, Manifest: manifest, Files: files}, nil
}

// Sources is every module of the profile that can run, as it runs; a module whose running
// version cannot be read or parsed is left out so it fails alone.
func (s *Store) Sources(profile string) ([]Source, error) {
	modules, err := s.List(profile)
	if err != nil {
		return nil, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	var sources []Source
	for _, m := range modules {
		if !m.Runs() {
			continue
		}
		source, err := s.running(profile, m.Name)
		if err != nil {
			continue
		}
		sources = append(sources, source)
	}
	return sources, nil
}

func (s *Store) runningFiles(profile, name string, running int) (Files, error) {
	if running == 0 {
		if s.isBuiltInLocked(name) {
			files, _ := Shipped(name)
			return files, nil
		}
		if pm, ok := s.pluginModuleLocked(name); ok {
			files := make(Files, len(pm.Files))
			for k, v := range pm.Files {
				files[k] = slices.Clone(v)
			}
			return files, nil
		}
		return nil, nil
	}
	return readFolder(s.VersionFolder(profile, name, running))
}

// Apply checks the module's folder and makes it the version that runs. A folder the same as an
// applied version makes no version: that version runs, and applied says whether it ran before.
// The checker runs only over a folder that holds scripts.
func (s *Store) Apply(profile, name string, check Check, now time.Time) (module Module, applied bool, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return Module{}, false, err
	}
	folder := s.Folder(profile, name)
	if info, err := os.Stat(folder); err != nil || !info.IsDir() {
		if s.isShippedLocked(name) {
			return Module{}, false, refused(CodeNotFound, "this profile has no folder for %s: edit it first", name)
		}
		return Module{}, false, notFound(name)
	}
	h, err := s.history(profile, name)
	if err != nil {
		return Module{}, false, err
	}
	number := h.newest() + 1
	versions := s.versions(profile, name)
	staging := filepath.Join(s.root, profile, ".versions", ".staging-"+name)
	if err := os.RemoveAll(staging); err != nil {
		return Module{}, false, err
	}
	defer os.RemoveAll(staging)
	files, err := readFolder(folder)
	if err != nil {
		return Module{}, false, err
	}
	if err := writeFolder(staging, files); err != nil {
		return Module{}, false, err
	}
	if err := copyExecutable(folder, staging, files); err != nil {
		return Module{}, false, err
	}
	manifest, err := ParseManifest(name, files)
	if err != nil {
		return Module{}, false, err
	}
	if err := manifest.refuseCallsToTimedPrograms(); err != nil {
		return Module{}, false, err
	}
	if h.Running == 0 && s.isShippedLocked(name) {
		shipped, err := s.runningFiles(profile, name, 0)
		if err != nil {
			return Module{}, false, err
		}
		if same(files, shipped) {
			module, err := s.module(profile, name)
			return module, false, err
		}
	}
	for _, earlier := range slices.Backward(h.Versions) {
		applied, err := s.runningFiles(profile, name, earlier.Number)
		if err != nil {
			return Module{}, false, err
		}
		if !same(files, applied) {
			continue
		}
		runs := earlier.Number != h.Running
		if runs {
			h.Running = earlier.Number
			if err := s.writeHistory(profile, name, h); err != nil {
				return Module{}, false, err
			}
		}
		module, err := s.module(profile, name)
		return module, runs, err
	}
	if files.HasScripts() {
		if err := check(staging, manifest); err != nil {
			return Module{}, false, err
		}
	}
	final := filepath.Join(versions, strconv.Itoa(number))
	if err := os.MkdirAll(versions, 0o755); err != nil {
		return Module{}, false, err
	}
	if err := os.RemoveAll(final); err != nil {
		return Module{}, false, err
	}
	if err := os.Rename(staging, final); err != nil {
		return Module{}, false, err
	}
	h.Versions = append(h.Versions, Version{Number: number, Previous: h.Running, AppliedAt: now.UTC()})
	h.Running = number
	if err := s.writeHistory(profile, name, h); err != nil {
		return Module{}, false, err
	}
	module, err = s.module(profile, name)
	return module, true, err
}

// Undo makes the version that ran before the running one run again, the built-in itself before a
// built-in module's first version. The folder keeps its files.
func (s *Store) Undo(profile, name string) (Module, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return Module{}, err
	}
	h, err := s.history(profile, name)
	if err != nil {
		return Module{}, err
	}
	if h.Running == 0 {
		if s.isShippedLocked(name) {
			return Module{}, refused(CodeNothingToUndo, "the shipped %s runs: no version ran before it", name)
		}
		if _, err := s.module(profile, name); err != nil {
			return Module{}, err
		}
		return Module{}, refused(CodeNothingToUndo, "no version of %s runs: apply it first", name)
	}
	current, _ := h.version(h.Running)
	if current.Previous == 0 && !s.isShippedLocked(name) {
		return Module{}, refused(CodeNothingToUndo, "version %d is the first applied version of %s", current.Number, name)
	}
	h.Running = current.Previous
	if err := s.writeHistory(profile, name, h); err != nil {
		return Module{}, err
	}
	return s.module(profile, name)
}

// Restore removes the profile's copy of a built-in module, its folder and its versions, so the
// built-in runs.
func (s *Store) Restore(profile, name string) (Module, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return Module{}, err
	}
	if !s.isShippedLocked(name) {
		if _, err := s.module(profile, name); err != nil {
			return Module{}, err
		}
		return Module{}, refused(CodeNotBuiltIn, "%s is not a shipped module: there is nothing to restore", name)
	}
	if err := os.RemoveAll(s.Folder(profile, name)); err != nil {
		return Module{}, err
	}
	if err := os.RemoveAll(s.versions(profile, name)); err != nil {
		return Module{}, err
	}
	return s.module(profile, name)
}

// Remove deletes one of the profile's own modules, its folder and its versions.
func (s *Store) Remove(profile, name string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return err
	}
	if s.isBuiltInLocked(name) {
		return refused(CodeBuiltIn, "%s is a built-in module: restore it to drop this profile's copy", name)
	}
	if pm, ok := s.pluginModuleLocked(name); ok {
		return refused(CodeBuiltIn, "%s comes from plugin %s: restore it to drop this profile's copy, or disable the plugin to remove it", name, pm.Plugin)
	}
	if _, err := s.module(profile, name); err != nil {
		return err
	}
	for _, owned := range []string{s.Folder(profile, name), s.versions(profile, name), s.DataFolder(profile, name), s.FilesFolder(profile, name), s.runFolders(profile, name), s.startsFile(profile, name)} {
		if err := os.RemoveAll(owned); err != nil {
			return err
		}
	}
	return nil
}

func (s *Store) RemoveProfile(profile string) error {
	profile = strings.TrimSpace(profile)
	if profile == "" {
		return nil
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	return os.RemoveAll(filepath.Join(s.root, profile))
}

// New writes a new module's folder. Nothing runs until it is applied.
func (s *Store) New(profile, name string, files Files) (Module, error) {
	if !ValidName(name) {
		return Module{}, refused(CodeBadName, "%q is not a module name: use lowercase letters, digits and dashes, starting with a letter", name)
	}
	if name == ReservedName {
		return Module{}, refused(CodeBadName, "%q is where screens read attn's own data; name the module otherwise", name)
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.builtInRefusal(name); err != nil {
		return Module{}, err
	}
	if s.isBuiltInLocked(name) {
		return Module{}, refused(CodeExists, "%s is a built-in module: edit it to change it", name)
	}
	if pm, ok := s.pluginModuleLocked(name); ok {
		return Module{}, refused(CodeExists, "%s comes from plugin %s: edit it to change it", name, pm.Plugin)
	}
	if _, err := s.module(profile, name); err == nil {
		return Module{}, refused(CodeExists, "this profile already has a module %s", name)
	}
	if err := writeFolder(s.Folder(profile, name), files); err != nil {
		return Module{}, err
	}
	return s.module(profile, name)
}

// Edit gives the folder to edit: a built-in module's shipped files the first time, or the
// running version's files when the folder is gone.
func (s *Store) Edit(profile, name string) (Module, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return Module{}, err
	}
	module, err := s.module(profile, name)
	if err != nil || module.Folder != "" {
		return module, err
	}
	files, err := s.runningFiles(profile, name, module.Running)
	if err != nil {
		return Module{}, err
	}
	if err := writeFolder(s.Folder(profile, name), files); err != nil {
		return Module{}, err
	}
	if module.Running > 0 {
		if err := copyExecutable(s.VersionFolder(profile, name, module.Running), s.Folder(profile, name), files); err != nil {
			return Module{}, err
		}
	} else if pm, ok := s.pluginModuleLocked(name); ok {
		if err := applyExecutables(s.Folder(profile, name), pm.Executables); err != nil {
			return Module{}, err
		}
	}
	return s.module(profile, name)
}

func (s *Store) history(profile, name string) (history, error) {
	var h history
	content, err := os.ReadFile(filepath.Join(s.versions(profile, name), "versions.json"))
	if errors.Is(err, fs.ErrNotExist) {
		return h, nil
	}
	if err != nil {
		return h, err
	}
	if err := json.Unmarshal(content, &h); err != nil {
		return h, fmt.Errorf("module %s: versions.json: %w", name, err)
	}
	return h, nil
}

func (s *Store) writeHistory(profile, name string, h history) error {
	content, err := json.MarshalIndent(h, "", "  ")
	if err != nil {
		return err
	}
	dir := s.versions(profile, name)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return err
	}
	tmp := filepath.Join(dir, ".versions.json.tmp")
	if err := os.WriteFile(tmp, content, 0o600); err != nil {
		return err
	}
	return os.Rename(tmp, filepath.Join(dir, "versions.json"))
}

func copyExecutable(from, to string, files Files) error {
	for name := range files {
		info, err := os.Stat(filepath.Join(from, filepath.FromSlash(name)))
		if err != nil {
			return err
		}
		if info.Mode().Perm()&0o111 != 0 {
			if err := os.Chmod(filepath.Join(to, filepath.FromSlash(name)), 0o755); err != nil {
				return err
			}
		}
	}
	return nil
}

func applyExecutables(dir string, executables map[string]bool) error {
	for name, exec := range executables {
		if !exec {
			continue
		}
		if err := os.Chmod(filepath.Join(dir, filepath.FromSlash(name)), 0o755); err != nil {
			return err
		}
	}
	return nil
}

func readFolder(dir string) (Files, error) {
	files := Files{}
	err := filepath.WalkDir(dir, func(at string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if at == dir {
			return nil
		}
		name := entry.Name()
		if strings.HasPrefix(name, ".") {
			if entry.IsDir() {
				return filepath.SkipDir
			}
			if name != ".luaurc" {
				return nil
			}
		}
		if entry.IsDir() {
			return nil
		}
		rel, err := filepath.Rel(dir, at)
		if err != nil {
			return err
		}
		if !entry.Type().IsRegular() {
			return refused(CodeBadFolder, "%s is not a regular file: a module's folder holds files and folders only", filepath.ToSlash(rel))
		}
		content, err := os.ReadFile(at)
		files[filepath.ToSlash(rel)] = content
		return err
	})
	return files, err
}

func writeFolder(dir string, files Files) error {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	for name, content := range files {
		target := filepath.Join(dir, filepath.FromSlash(name))
		if err := os.MkdirAll(filepath.Dir(target), 0o755); err != nil {
			return err
		}
		if err := os.WriteFile(target, content, 0o644); err != nil {
			return err
		}
	}
	return nil
}

func isLuauFile(name string) bool {
	return strings.HasSuffix(name, ".luau") || path.Base(name) == ".luaurc"
}

func (s Source) runsLuau() bool {
	for _, declared := range s.Manifest.Programs {
		for _, arg := range declared.Run {
			if strings.Contains(strings.ToLower(arg), "luau") {
				return true
			}
		}
	}
	for name, content := range s.Files {
		if name == ManifestName || isLuauFile(name) {
			continue
		}
		if bytes.Contains(bytes.ToLower(content), []byte("luau")) {
			return true
		}
	}
	return false
}

// ProgramHash names what a program runs from: every file of the version except module.toml (and the
// module's Luau files unless a program's run line or another non-Luau file mentions luau), plus the
// program's own entry.
func (s Source) ProgramHash(program Program) string {
	countLuau := s.runsLuau()
	sum := sha256.New()
	field := func(text string) { fmt.Fprintf(sum, "%d:%s", len(text), text) }
	for _, arg := range program.Run {
		field(arg)
	}
	field(fmt.Sprintf("always=%t every=%s", program.When == WhenAlways, program.Every))
	if program.When == WhenShown {
		field("when=shown")
	}
	for _, name := range slices.Sorted(maps.Keys(s.Files)) {
		if name == ManifestName || (!countLuau && isLuauFile(name)) {
			continue
		}
		field(name)
		field(string(s.Files[name]))
	}
	return hex.EncodeToString(sum.Sum(nil))
}

func same(a, b Files) bool {
	if len(a) != len(b) {
		return false
	}
	for name, content := range a {
		other, ok := b[name]
		if !ok || !bytes.Equal(content, other) {
			return false
		}
	}
	return true
}
