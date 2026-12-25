package modules

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"
)

// history is a module's versions.json. Ran is the order in which versions ran, newest last, 0 being
// the shipped module, which also runs before the first of them. Shipped is the hash of the shipped
// files last written into the module's folder: while the folder still has it, the folder follows
// what ships. Writing is the version whose files attn is writing into the folder.
type history struct {
	Ran      []int     `json:"ran"`
	Versions []Version `json:"versions"`
	Shipped  string    `json:"shipped,omitempty"`
	Writing  *int      `json:"writing,omitempty"`
}

func (h history) running() int {
	if len(h.Ran) == 0 {
		return 0
	}
	return h.Ran[len(h.Ran)-1]
}

func (h history) ranBefore() int {
	if len(h.Ran) < 2 {
		return 0
	}
	return h.Ran[len(h.Ran)-2]
}

func (h history) version(number int) (Version, bool) {
	for _, v := range h.Versions {
		if v.Number == number {
			return v, true
		}
	}
	return Version{}, false
}

func (h history) holding(hash string) (at int) {
	return slices.IndexFunc(h.Versions, func(v Version) bool { return v.Hash == hash })
}

func (h history) newest() int {
	newest := 0
	for _, v := range h.Versions {
		newest = max(newest, v.Number)
	}
	return newest
}

func (h history) storedBytes() int64 {
	counted := map[string]bool{}
	total := int64(0)
	for _, v := range h.Versions {
		for _, file := range v.Files {
			if !counted[file.Hash] {
				counted[file.Hash] = true
				total += file.Size
			}
		}
	}
	return total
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
	if slices.ContainsFunc(h.Versions, func(v Version) bool { return v.Files == nil }) {
		return s.fromFolders(profile, name, content)
	}
	return h, nil
}

func (s *Store) writeHistory(profile, name string, h history) error {
	content, err := json.Marshal(h)
	if err != nil {
		return err
	}
	return writeDurably(filepath.Join(s.versions(profile, name), "versions.json"), content)
}

// fromFolders reads the history of a home that kept each version whole in a numbered folder. The
// one that runs becomes version 1, and the others go. When it cannot be read, all of them stay.
func (s *Store) fromFolders(profile, name string, content []byte) (history, error) {
	var old struct {
		Running  int       `json:"running"`
		Versions []Version `json:"versions"`
		Shipped  string    `json:"shipped"`
	}
	if err := json.Unmarshal(content, &old); err != nil {
		return history{}, fmt.Errorf("module %s: versions.json: %w", name, err)
	}
	h := history{Shipped: old.Shipped}
	for _, version := range old.Versions {
		if version.Number != old.Running {
			continue
		}
		folder := filepath.Join(s.versions(profile, name), strconv.Itoa(version.Number))
		held, err := readFolder(folder)
		if errors.Is(err, fs.ErrNotExist) {
			break
		}
		if err != nil {
			return history{}, fmt.Errorf("version %d of %s, the one that runs, cannot be read from %s, so attn leaves its versions as they are: %v", version.Number, name, folder, err)
		}
		if err := s.keep(profile, name, &h, held, version); err != nil {
			return history{}, err
		}
		h.Ran = []int{h.newest()}
	}
	return h, s.writeHistory(profile, name, h)
}

// removeOldLayout removes what a home that kept each version whole left beside the history: the
// numbered folders, and the folders it swapped, unless one still holds something of the person's.
func (s *Store) removeOldLayout(profile, name string) error {
	entries, err := os.ReadDir(s.versions(profile, name))
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	var old []string
	for _, entry := range entries {
		if _, err := strconv.Atoi(entry.Name()); err == nil && entry.IsDir() {
			old = append(old, filepath.Join(s.versions(profile, name), entry.Name()))
		}
	}
	for _, prefix := range []string{".next-", ".last-"} {
		swapped := filepath.Join(s.root, profile, ".versions", prefix+name)
		if !holdsOthers(swapped) {
			old = append(old, swapped)
		}
	}
	for _, folder := range old {
		if err := os.RemoveAll(folder); err != nil {
			return err
		}
	}
	return nil
}

func (s *Store) storedFile(profile, name, hash string) string {
	return filepath.Join(s.versions(profile, name), "files", hash)
}

// keep stores the files of a new version, each once, and adds the version to the history.
func (s *Store) keep(profile, name string, h *history, files contents, version Version) error {
	version.Number, version.Hash = h.newest()+1, files.hash()
	version.Files = make(map[string]storedFile, len(files.Files))
	for file, content := range files.Files {
		sum := sha256.Sum256(content)
		hash := hex.EncodeToString(sum[:])
		version.Files[file] = storedFile{Hash: hash, Size: int64(len(content)), Executable: files.Executables[file]}
		stored := s.storedFile(profile, name, hash)
		if info, err := os.Stat(stored); err == nil && info.Size() == int64(len(content)) {
			continue
		}
		if err := writeDurably(stored, content); err != nil {
			return err
		}
	}
	h.Versions = append(h.Versions, version)
	return nil
}

// versionContents is a copy the caller owns, so a source it goes into never changes under a reader.
func (s *Store) versionContents(profile, name string, h history, number int) (contents, error) {
	if number == 0 {
		shipped, ok := s.shippedLocked(name)
		if !ok {
			return contents{}, notFound(name)
		}
		return shipped.clone(), nil
	}
	version, ok := h.version(number)
	if !ok {
		return contents{}, noVersion(name, number)
	}
	held := contents{Files: make(Files, len(version.Files)), Executables: map[string]bool{}}
	for file, stored := range version.Files {
		content, err := os.ReadFile(s.storedFile(profile, name, stored.Hash))
		if err != nil {
			return contents{}, fmt.Errorf("version %d of %s: %s: %w", number, name, file, err)
		}
		held.Files[file] = content
		if stored.Executable {
			held.Executables[file] = true
		}
	}
	return held, nil
}

func noVersion(name string, number int) *Refusal {
	return refused(CodeNotFound, "%s has no version %d", name, number)
}

// writeVersion makes the module's folder hold exactly a version's files, and saves the history. It
// first keeps the files the folder holds, when no version has them. The history says what is being
// written until it is done, so a home that stops halfway finishes it.
func (s *Store) writeVersion(profile, name string, h *history, number int, now time.Time) error {
	version, err := s.versionContents(profile, name, *h, number)
	if err != nil {
		return err
	}
	folder := s.Folder(profile, name)
	held, err := replaceable(folder, version)
	if err != nil {
		return err
	}
	if err := s.keepHeld(profile, name, h, held, now); err != nil {
		return err
	}
	h.Writing = &number
	if err := s.writeHistory(profile, name, *h); err != nil {
		return err
	}
	if err := writeFolder(folder, held, version); err != nil {
		return err
	}
	h.Writing = nil
	if number == 0 {
		h.Shipped = version.hash()
	}
	return s.writeHistory(profile, name, *h)
}

// replaceable is the module files a folder holds, none when there is no folder. It refuses a folder
// that attn cannot keep, or in which it cannot write the files of with.
func replaceable(folder string, with contents) (contents, error) {
	if !isFolder(folder) {
		return contents{}, nil
	}
	held, err := readFolder(folder)
	if err != nil {
		return contents{}, cannotKeep(err)
	}
	left, err := leftInFolders(folder, held, with)
	if err != nil {
		return contents{}, err
	}
	if len(left) > 0 {
		return contents{}, refused(CodeBadFolder, "a file here has the name of a folder in %s that still holds %s, so nothing changed", folder, strings.Join(left, ", "))
	}
	return held, nil
}

func cannotKeep(err error) error {
	if refusal, ok := AsRefusal(err); ok {
		return refusedFor(refusal.Code, "attn keeps the folder's files before it writes there, and cannot keep these, so nothing changed: ", "; ", refusal.Problems)
	}
	return err
}

func (s *Store) keepHeld(profile, name string, h *history, held contents, now time.Time) error {
	hash := held.hash()
	shipped, _ := s.shippedLocked(name)
	if len(held.Files) == 0 || hash == shipped.hash || hash == h.Shipped || h.holding(hash) >= 0 {
		return nil
	}
	return s.keep(profile, name, h, held, Version{AppliedAt: now.UTC(), MadeBy: Maker{Kind: MadeByFolder}, NotRun: true})
}

// finishWriting writes the version again that a home was writing into the folder when it stopped.
func (s *Store) finishWriting(profile, name string, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	h, err := s.history(profile, name)
	if err != nil || h.Writing == nil {
		return err
	}
	return s.writeVersion(profile, name, &h, *h.Writing, now)
}

// SetUp gives a built-in module its folder in the profile, and brings a folder that still holds
// the shipped files it was written with to the ones shipped now. A folder changed since is the
// person's, and stays. It finishes what a home that stopped left half done in any module.
func (s *Store) SetUp(profile, name string, now time.Time) error {
	if err := s.finishWriting(profile, name, now); err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.removedProfiles[profile] {
		return nil
	}
	h, err := s.history(profile, name)
	if err != nil {
		return err
	}
	if err := s.removeOldLayout(profile, name); err != nil {
		return err
	}
	shipped, ok := s.shippedLocked(name)
	if !ok {
		return nil
	}
	folder := s.Folder(profile, name)
	if !isFolder(folder) {
		if !s.isBuiltInLocked(name) {
			return nil
		}
		return s.writeVersion(profile, name, &h, h.running(), now)
	}
	if h.Shipped == "" || h.Shipped == shipped.hash {
		return nil
	}
	if held, err := readFolder(folder); err != nil || held.hash() != h.Shipped {
		return nil
	}
	return s.writeVersion(profile, name, &h, 0, now)
}

// Undo makes the version that ran before the running one run again, or version *to, 0 being the
// shipped module, and writes its files into the module's folder. A version that has not run is taken
// from the folder as a save is: a problem in it leaves the running version, and Undo does not refuse.
func (s *Store) Undo(profile, name string, to *int, check Check, now time.Time) (Taken, error) {
	var taken Taken
	var written Version
	undo := func() (bool, error) {
		var err error
		taken, written, err = s.undo(profile, name, to, now)
		return taken.Ran, err
	}
	var err error
	if manifest, runs := s.undoRuns(profile, name, to); runs {
		_, err = s.switchTo(profile, manifest, undo)
	} else {
		_, err = undo()
	}
	if err != nil || !written.NotRun {
		return taken, err
	}
	kept := taken.Kept
	taken, err = s.Take(profile, name, written.MadeBy, check, now)
	taken.Kept = kept
	if err != nil && !errors.Is(err, context.Canceled) {
		taken.Module, err = s.Get(profile, name)
	}
	return taken, err
}

// undoRuns is the manifest of the version an undo runs at once, when it runs one that reads.
func (s *Store) undoRuns(profile, name string, to *int) (Manifest, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	h, err := s.history(profile, name)
	if err != nil {
		return Manifest{}, false
	}
	version, err := s.undone(name, &h, to)
	if err != nil || version.NotRun {
		return Manifest{}, false
	}
	held, err := s.versionContents(profile, name, h, version.Number)
	if err != nil {
		return Manifest{}, false
	}
	manifest, err := ParseManifest(name, held.Files)
	return manifest, err == nil
}

func (s *Store) undone(name string, h *history, to *int) (Version, error) {
	if to == nil {
		return s.undoOne(name, h)
	}
	return s.goTo(name, h, *to)
}

func (s *Store) undo(profile, name string, to *int, now time.Time) (taken Taken, written Version, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return Taken{}, Version{}, err
	}
	module, err := s.module(profile, name)
	if err != nil {
		return Taken{}, Version{}, err
	}
	h, err := s.history(profile, name)
	if err != nil {
		return Taken{}, Version{}, err
	}
	written, err = s.undone(name, &h, to)
	if err != nil {
		return Taken{}, Version{}, err
	}
	newest := h.newest()
	pluginsOwn := module.Plugin != "" && module.Folder == "" && module.Running == 0
	if !pluginsOwn || written.Number != 0 {
		err = s.writeVersion(profile, name, &h, written.Number, now)
	}
	after, readErr := s.history(profile, name)
	taken.Ran = readErr == nil && after.running() != module.Running
	if err != nil {
		return taken, written, err
	}
	if h.newest() > newest {
		taken.Kept = h.newest()
	}
	key := moduleKey{profile, name}
	if !written.NotRun {
		taken.ProblemsChanged = len(s.found[key].problems) > 0
		delete(s.found, key)
	}
	taken.Module, err = s.module(profile, name)
	return taken, written, err
}

func (s *Store) undoOne(name string, h *history) (Version, error) {
	before, shipped := h.ranBefore(), s.isShippedLocked(name)
	switch {
	case len(h.Ran) == 0 && shipped:
		return Version{}, refused(CodeNothingToUndo, "the shipped %s runs: no version ran before it", name)
	case len(h.Ran) == 0:
		return Version{}, refused(CodeNothingToUndo, "no version of %s runs: fix the problems module show lists for its folder", name)
	case before == 0 && !shipped:
		return Version{}, refused(CodeNothingToUndo, "version %d is the first version of %s", h.running(), name)
	}
	h.Ran = h.Ran[:len(h.Ran)-1]
	version, _ := h.version(before)
	return version, nil
}

func (s *Store) goTo(name string, h *history, number int) (Version, error) {
	version, ok := h.version(number)
	switch {
	case number == 0 && !s.isShippedLocked(name):
		return Version{}, refused(CodeNotBuiltIn, "%s is not a shipped module: it has no shipped version to run", name)
	case number != 0 && !ok:
		return Version{}, noVersion(name, number)
	}
	if number != h.running() && !version.NotRun {
		h.Ran = append(h.Ran, number)
	}
	return version, nil
}
