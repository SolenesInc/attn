package modules

import (
	"bytes"
	"crypto/sha256"
	"embed"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path"
	"path/filepath"
	"slices"
	"sort"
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

type MakerKind string

const (
	MadeByFolder MakerKind = "folder"
	MadeByPerson MakerKind = "person"
	MadeByAgent  MakerKind = "agent"
)

// A Maker is who made a version: a save in the folder, or the person or agent session that asked.
type Maker struct {
	Kind    MakerKind `json:"kind"`
	Session string    `json:"session,omitempty"`
}

// A Version is one state of a module's folder. NotRun marks one that attn kept before it wrote over
// the folder, until a check of the same files passes.
type Version struct {
	Number    int                   `json:"version"`
	AppliedAt time.Time             `json:"applied_at"`
	MadeBy    Maker                 `json:"made_by"`
	NotRun    bool                  `json:"not_run,omitempty"`
	Hash      string                `json:"hash"`
	Files     map[string]storedFile `json:"files"`
}

// storedFile names a file's content in the module's store by its hash.
type storedFile struct {
	Hash       string `json:"hash"`
	Size       int64  `json:"size"`
	Executable bool   `json:"executable,omitempty"`
}

type Module struct {
	Name        string
	BuiltIn     bool
	Plugin      string
	Folder      string
	Running     int
	Versions    []Version
	StoredBytes int64
	Changed     bool
	Problems    []Problem
}

func (m Module) Runs() bool { return m.Running > 0 || m.BuiltIn || m.Plugin != "" }

type PluginModule struct {
	Plugin      string
	Files       Files
	Executables map[string]bool
}

type Source struct {
	Name        string
	Plugin      string
	Version     int
	Manifest    Manifest
	Files       Files
	Executables map[string]bool
}

// Check runs the script checker over a module's folder and gives the problems of its scripts.
type Check func(dir string, manifest Manifest) ([]Problem, error)

// Store keeps each profile's modules: the folder a person or agent edits at
// <root>/<profile>/<name>/, and its history at <root>/<profile>/.versions/<name>/versions.json,
// beside files/, which holds each file of the versions once, named by the hash of its content.
type Store struct {
	root            string
	mu              sync.Mutex
	pluginModules   map[string]shippedModule
	pluginGate      func() error
	gates           map[string]func() error
	switching       Switching
	found           map[moduleKey]foundFolder
	removedProfiles map[string]bool
}

type moduleKey struct{ profile, name string }

// foundFolder is what the last take of a module's folder found in it.
type foundFolder struct {
	hash     string
	problems []Problem
}

type shippedModule struct {
	plugin string
	contents
	hash string
}

func NewStore(root string) *Store {
	return &Store{root: root, found: map[moduleKey]foundFolder{}, removedProfiles: map[string]bool{}}
}

func (s *Store) SetPluginModuleGate(refuse func() error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.pluginGate = refuse
}

// Switching calls run, which makes a version with the manifest to the one that runs and says whether
// another ran before, or refuses the version and leaves the running one.
type Switching func(profile string, to Manifest, run func() bool) error

// SetSwitching has every take, push and undo switch versions through through.
func (s *Store) SetSwitching(through Switching) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.switching = through
}

func (s *Store) switchTo(profile string, to Manifest, run func() (bool, error)) (ran bool, err error) {
	s.mu.Lock()
	through := s.switching
	s.mu.Unlock()
	if through == nil {
		return run()
	}
	refusal := through(profile, to, func() bool {
		ran, err = run()
		return ran
	})
	return ran, errors.Join(err, refusal)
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

// Access refuses a name no module has, and a built-in module whose setting is off.
func (s *Store) Access(name string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.access(name)
}

func (s *Store) access(name string) error {
	if err := knownName(name); err != nil {
		return err
	}
	return s.builtInRefusal(name)
}

func (s *Store) SetPluginModules(provided map[string]PluginModule) {
	cloned := make(map[string]shippedModule, len(provided))
	for name, entry := range provided {
		shipped := contents{Files: entry.Files, Executables: entry.Executables}.clone()
		cloned[name] = shippedModule{plugin: entry.Plugin, contents: shipped, hash: shipped.hash()}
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

func (s *Store) pluginModuleLocked(name string) (shippedModule, bool) {
	if BuiltIn(name) || s.pluginGate != nil && s.pluginGate() != nil {
		return shippedModule{}, false
	}
	entry, ok := s.pluginModules[name]
	return entry, ok
}

// shippedLocked is the module as attn or a plugin ships it, when one does.
func (s *Store) shippedLocked(name string) (shippedModule, bool) {
	if s.isBuiltInLocked(name) {
		return shippedBuiltIns()[name], true
	}
	return s.pluginModuleLocked(name)
}

func (s *Store) isShippedLocked(name string) bool {
	_, ok := s.shippedLocked(name)
	return ok
}

func (s *Store) Folder(profile, name string) string { return filepath.Join(s.root, profile, name) }

func (s *Store) versions(profile, name string) string {
	return filepath.Join(s.root, profile, ".versions", name)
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
func (s *Store) RunFolder(profile, program string, source Source) (string, error) {
	dir := filepath.Join(s.runFolders(profile, source.Name), program)
	if err := os.RemoveAll(dir); err != nil {
		return "", err
	}
	syscall.ForkLock.RLock()
	defer syscall.ForkLock.RUnlock()
	return dir, writeFolder(dir, contents{}, contents{Files: source.Files, Executables: source.Executables})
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
			module = Module{Name: name, BuiltIn: s.isBuiltInLocked(name), Problems: problemsOf(err)}
			if folder := s.Folder(profile, name); isFolder(folder) {
				module.Folder = folder
			}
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
	m := Module{Name: name, BuiltIn: s.isBuiltInLocked(name), Running: h.running(), Versions: h.Versions, StoredBytes: h.storedBytes()}
	if pm, ok := s.pluginModuleLocked(name); ok {
		m.Plugin = pm.plugin
	}
	if folder := s.Folder(profile, name); isFolder(folder) {
		m.Folder = folder
	}
	if m.Folder == "" && !m.Runs() && len(h.Versions) == 0 {
		return Module{}, notFound(name)
	}
	if found, taken := s.found[moduleKey{profile, name}]; taken && m.Folder != "" {
		m.Problems = found.problems
		m.Changed = len(found.problems) > 0 || found.hash != s.runningHash(name, h)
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
	version := h.running()
	if version == 0 && !s.isShippedLocked(name) {
		return Source{}, notFound(name)
	}
	running, err := s.versionContents(profile, name, h, version)
	if err != nil {
		return Source{}, err
	}
	manifest, err := ParseManifest(name, running.Files)
	if err != nil {
		return Source{}, err
	}
	plugin := ""
	if version == 0 {
		if pm, ok := s.pluginModuleLocked(name); ok {
			plugin = pm.plugin
		}
	}
	return Source{Name: name, Plugin: plugin, Version: version, Manifest: manifest, Files: running.Files, Executables: running.Executables}, nil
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

func (s *Store) runningHash(name string, h history) string {
	running := h.running()
	if running == 0 {
		shipped, _ := s.shippedLocked(name)
		return shipped.hash
	}
	version, _ := h.version(running)
	return version.Hash
}

// Remove deletes one of the profile's own modules, its folder and its versions.
func (s *Store) Remove(profile, name string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return err
	}
	if s.isBuiltInLocked(name) {
		return refused(CodeBuiltIn, "%s is a built-in module: restore it to run it as attn ships it", name)
	}
	if pm, ok := s.pluginModuleLocked(name); ok {
		return refused(CodeBuiltIn, "%s comes from plugin %s: restore it to run it as the plugin ships it, or disable the plugin to remove it", name, pm.plugin)
	}
	if _, err := s.module(profile, name); err != nil {
		return err
	}
	for _, owned := range []string{s.Folder(profile, name), s.versions(profile, name), s.DataFolder(profile, name), s.FilesFolder(profile, name), s.runFolders(profile, name), s.startsFile(profile, name)} {
		if err := os.RemoveAll(owned); err != nil {
			return err
		}
	}
	delete(s.found, moduleKey{profile, name})
	return nil
}

func (s *Store) RemoveProfile(profile string) error {
	profile = strings.TrimSpace(profile)
	if profile == "" {
		return nil
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	s.removedProfiles[profile] = true
	maps.DeleteFunc(s.found, func(key moduleKey, _ foundFolder) bool { return key.profile == profile })
	return os.RemoveAll(filepath.Join(s.root, profile))
}

func refuseBadName(name string) error {
	switch {
	case !ValidName(name):
		return refused(CodeBadName, "%q is not a module name: use lowercase letters, digits and dashes, starting with a letter", name)
	case name == ReservedName:
		return refused(CodeBadName, "%q is where screens read attn's own data; name the module otherwise", name)
	}
	return nil
}

// New writes a new module's folder. A take of the folder runs it.
func (s *Store) New(profile, name string, files Files) (Module, error) {
	if err := refuseBadName(name); err != nil {
		return Module{}, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.builtInRefusal(name); err != nil {
		return Module{}, err
	}
	if s.isBuiltInLocked(name) {
		return Module{}, refused(CodeExists, "%s is a built-in module: to change it, pull it and push the changed copy", name)
	}
	if pm, ok := s.pluginModuleLocked(name); ok {
		return Module{}, refused(CodeExists, "%s comes from plugin %s: to change it, pull it and push the changed copy", name, pm.plugin)
	}
	_, err := s.module(profile, name)
	if err == nil {
		return Module{}, refused(CodeExists, "this profile already has a module %s", name)
	}
	if refusal, ok := AsRefusal(err); !ok || refusal.Code != CodeNotFound {
		return Module{}, err
	}
	if err := writeFolder(s.Folder(profile, name), contents{}, contents{Files: files}); err != nil {
		return Module{}, err
	}
	return s.module(profile, name)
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
		if name == ManifestName || !PartOfModule(name) || (!countLuau && isLuauFile(name)) {
			continue
		}
		field(name)
		field(string(s.Files[name]))
	}
	return hex.EncodeToString(sum.Sum(nil))
}
