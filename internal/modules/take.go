package modules

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"time"
)

// Taken is what a take did: Ran says that another version runs than before, and ProblemsChanged
// that the folder's problems are others than the last take found.
type Taken struct {
	Module          Module
	Ran             bool
	ProblemsChanged bool
}

// Take checks the module's folder and makes it the version that runs. A folder with a problem
// changes nothing: the store keeps its problems, and Take refuses with them. A folder the same as
// the shipped module or an earlier version makes no version: that one runs. The takes, undos and
// removals of one module must not overlap; those of others may, also while check runs.
func (s *Store) Take(profile, name string, by Maker, check Check, now time.Time) (Taken, error) {
	if err := s.takeable(profile, name); err != nil {
		return Taken{ProblemsChanged: s.keepFound(profile, name, nil)}, err
	}
	folder, err := readFolder(s.Folder(profile, name))
	found := foundFolder{}
	ran := false
	if err == nil {
		found.hash = folder.hash()
		ran, err = s.run(profile, name, folder, Version{Hash: found.hash, MadeBy: by, AppliedAt: now.UTC()}, check)
	}
	if errors.Is(err, context.Canceled) {
		return Taken{}, err
	}
	found.problems = problemsOf(err)
	taken := Taken{Ran: ran, ProblemsChanged: s.keepFound(profile, name, &found)}
	if err != nil {
		return taken, err
	}
	taken.Module, err = s.Get(profile, name)
	return taken, err
}

func (s *Store) takeable(profile, name string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return err
	}
	if !isFolder(s.Folder(profile, name)) {
		if s.isShippedLocked(name) {
			return refused(CodeNotFound, "this profile has no folder for %s: edit it first", name)
		}
		return notFound(name)
	}
	return nil
}

// keepFound keeps what a take found in the module's folder, nil for no folder, and says whether
// its problems changed.
func (s *Store) keepFound(profile, name string, found *foundFolder) (problemsChanged bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	key := moduleKey{profile, name}
	before := s.found[key].problems
	if found == nil || s.removedProfiles[profile] {
		delete(s.found, key)
		return len(before) > 0
	}
	s.found[key] = *found
	return !slices.Equal(before, found.problems)
}

// Problems is what the last take of the module's folder found wrong with it.
func (s *Store) Problems(profile, name string) []Problem {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.found[moduleKey{profile, name}].problems
}

func (s *Store) run(profile, name string, folder contents, version Version, check Check) (ran bool, err error) {
	manifest, err := ParseManifest(name, folder.Files)
	if err != nil {
		return false, err
	}
	if err := manifest.refuseCallsToTimedPrograms(); err != nil {
		return false, err
	}
	known, ran, err := s.runKnown(profile, name, version.Hash)
	if known || err != nil {
		return ran, err
	}
	staging := filepath.Join(s.root, profile, ".versions", ".staging-"+name)
	if err := os.RemoveAll(staging); err != nil {
		return false, err
	}
	defer os.RemoveAll(staging)
	if err := writeFolder(staging, folder); err != nil {
		return false, err
	}
	if folder.Files.HasScripts() {
		problems, err := check(staging, manifest)
		if err != nil {
			return false, err
		}
		if len(problems) > 0 {
			return false, refusedFor(CodeBadScript, "a script failed its check, so the running version stays:\n", "\n", problems)
		}
	}
	return true, s.runNext(profile, name, staging, version)
}

// runKnown runs the shipped module or the earlier version whose files hash to hash, when there is
// one. The untouched copy of a module that nothing ships now, such as a disabled plugin's, runs
// nothing.
func (s *Store) runKnown(profile, name, hash string) (known, ran bool, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	h, err := s.history(profile, name)
	if err != nil {
		return false, false, err
	}
	number, recorded := 0, h.Shipped
	if shipped, ok := s.shippedLocked(name); ok && shipped.hash == hash {
		known, recorded = true, hash
	} else if !ok && h.Shipped == hash {
		known = true
	} else {
		for _, earlier := range slices.Backward(h.Versions) {
			if earlier.Hash == hash {
				known, number = true, earlier.Number
				break
			}
		}
	}
	ran = known && number != h.Running
	if !ran && recorded == h.Shipped {
		return known, false, nil
	}
	h.Running, h.Shipped = number, recorded
	return known, ran, s.writeHistory(profile, name, h)
}

func (s *Store) runNext(profile, name, staging string, version Version) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.removedProfiles[profile] {
		return notFound(name)
	}
	h, err := s.history(profile, name)
	if err != nil {
		return err
	}
	version.Number, version.Previous = h.newest()+1, h.Running
	versions := s.versions(profile, name)
	if err := os.MkdirAll(versions, 0o755); err != nil {
		return err
	}
	kept := filepath.Join(versions, strconv.Itoa(version.Number))
	if err := os.RemoveAll(kept); err != nil {
		return err
	}
	if err := os.Rename(staging, kept); err != nil {
		return err
	}
	h.Versions = append(h.Versions, version)
	h.Running = version.Number
	return s.writeHistory(profile, name, h)
}

// SetUp gives a built-in module its folder in the profile, and brings a folder that still holds
// the shipped files it was written with to the ones shipped now. A folder changed since is the
// person's, and stays.
func (s *Store) SetUp(profile, name string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	shipped, ok := s.shippedLocked(name)
	if !ok || s.removedProfiles[profile] {
		return nil
	}
	h, err := s.history(profile, name)
	if err != nil {
		return err
	}
	folder := s.Folder(profile, name)
	if !isFolder(folder) {
		if !s.isBuiltInLocked(name) {
			return nil
		}
		return s.writeRunning(profile, name, h)
	}
	if h.Shipped == "" || h.Shipped == shipped.hash {
		return nil
	}
	if held, err := readFolder(folder); err != nil || held.hash() != h.Shipped {
		return nil
	}
	return s.writeShipped(profile, name, h)
}

// writeRunning writes what runs into the module's missing folder.
func (s *Store) writeRunning(profile, name string, h history) error {
	if h.Running == 0 && s.isShippedLocked(name) {
		return s.writeShipped(profile, name, h)
	}
	running, err := s.runningContents(profile, name, h.Running)
	if err != nil {
		return err
	}
	return s.replaceFolder(profile, name, running)
}

// writeShipped writes a module's shipped files into its folder and records their hash.
func (s *Store) writeShipped(profile, name string, h history) error {
	shipped, _ := s.shippedLocked(name)
	if err := s.replaceFolder(profile, name, shipped.contents); err != nil {
		return err
	}
	h.Shipped = shipped.hash
	return s.writeHistory(profile, name, h)
}

// replaceFolder swaps the module's whole folder, so a home that stops in the middle leaves the old
// folder, the new one or none, and never a mix that would pass for the person's own change.
func (s *Store) replaceFolder(profile, name string, with contents) error {
	folder := s.Folder(profile, name)
	next := filepath.Join(s.root, profile, ".versions", ".next-"+name)
	last := filepath.Join(s.root, profile, ".versions", ".last-"+name)
	for _, left := range []string{next, last} {
		if err := os.RemoveAll(left); err != nil {
			return err
		}
	}
	if err := writeFolder(next, with); err != nil {
		return err
	}
	if err := os.Rename(folder, last); err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	if err := os.Rename(next, folder); err != nil {
		return err
	}
	if err := keepOthers(last, folder); err != nil {
		return err
	}
	return os.RemoveAll(last)
}

// keepOthers moves what is no part of the module, such as a .git, into the folder that replaces
// the one it was in.
func keepOthers(last, folder string) error {
	entries, err := os.ReadDir(last)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	for _, entry := range entries {
		if PartOfModule(entry.Name()) {
			continue
		}
		if err := os.Rename(filepath.Join(last, entry.Name()), filepath.Join(folder, entry.Name())); err != nil {
			return err
		}
	}
	return nil
}
