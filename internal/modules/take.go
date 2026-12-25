package modules

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"time"
)

// Taken is what a take or an undo did: Ran says that another version runs than before, and
// ProblemsChanged that the folder's problems are others than the last take found. Kept is the
// version an undo or a push kept the folder's files as, when no version held them. Made says that a
// push made a version.
type Taken struct {
	Module          Module
	Ran             bool
	Made            bool
	ProblemsChanged bool
	Kept            int
}

// Take checks the module's folder and makes it the version that runs. A folder with a problem
// changes nothing: the store keeps its problems, and Take refuses with them. A folder the same as
// the shipped module or an earlier version makes no version: that one runs, after a check when it
// has not run before. The takes, undos and
// removals of one module must not overlap; those of others may, also while check runs.
func (s *Store) Take(profile, name string, by Maker, check Check, now time.Time) (Taken, error) {
	if err := s.takeable(profile, name); err != nil {
		return Taken{ProblemsChanged: s.keepFound(profile, name, nil)}, err
	}
	err := s.finishWriting(profile, name, now)
	folder, found, ran := contents{}, foundFolder{}, false
	if err == nil {
		folder, err = readFolder(s.Folder(profile, name))
	}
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
	manifest, err := parseRunnable(name, folder.Files)
	if err != nil {
		return false, err
	}
	known, err := s.known(profile, name, version.Hash)
	if err != nil {
		return false, err
	}
	if known {
		return s.switchTo(profile, manifest, func() (bool, error) { return s.runKnown(profile, name, version.Hash) })
	}
	if err := s.checkScripts(profile, name, folder, manifest, check); err != nil {
		return false, err
	}
	return s.switchTo(profile, manifest, func() (bool, error) {
		err := s.runChecked(profile, name, folder, version)
		return err == nil, err
	})
}

// parseRunnable reads module.toml as a folder that is to run must have it.
func parseRunnable(name string, files Files) (Manifest, error) {
	manifest, err := ParseManifest(name, files)
	if err != nil {
		return Manifest{}, err
	}
	return manifest, manifest.refuseCallsToTimedPrograms()
}

// checkScripts checks the scripts of files that are no version's yet, in a folder of their own.
func (s *Store) checkScripts(profile, name string, folder contents, manifest Manifest, check Check) error {
	if !folder.Files.HasScripts() {
		return nil
	}
	staging := filepath.Join(s.root, profile, ".versions", ".staging-"+name)
	if err := os.RemoveAll(staging); err != nil {
		return err
	}
	defer os.RemoveAll(staging)
	if err := writeFolder(staging, contents{}, folder); err != nil {
		return err
	}
	problems, err := check(staging, manifest)
	if err != nil {
		return err
	}
	if len(problems) > 0 {
		return refusedFor(CodeBadScript, "a script failed its check, so the running version stays:\n", "\n", problems)
	}
	return nil
}

func (s *Store) known(profile, name, hash string) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	h, err := s.history(profile, name)
	if err != nil {
		return false, err
	}
	_, known := s.knownVersion(name, h, hash)
	return known, nil
}

// knownVersion is the shipped module, 0, or the version that ran before whose files hash to hash. The
// untouched copy of a module that nothing ships now, such as a disabled plugin's, is 0 too.
func (s *Store) knownVersion(name string, h history, hash string) (number int, known bool) {
	shipped, ok := s.shippedLocked(name)
	if ok && shipped.hash == hash || !ok && h.Shipped == hash {
		return 0, true
	}
	if at := h.holding(hash); at >= 0 && !h.Versions[at].NotRun {
		return h.Versions[at].Number, true
	}
	return 0, false
}

func (s *Store) runKnown(profile, name, hash string) (ran bool, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	h, err := s.history(profile, name)
	if err != nil {
		return false, err
	}
	number, known := s.knownVersion(name, h, hash)
	recorded := h.Shipped
	if shipped, ok := s.shippedLocked(name); ok && shipped.hash == hash {
		recorded = hash
	}
	ran = known && number != h.running()
	if !ran && recorded == h.Shipped {
		return false, nil
	}
	if ran {
		h.Ran = append(h.Ran, number)
	}
	h.Shipped = recorded
	return ran, s.writeHistory(profile, name, h)
}

// runChecked runs files that passed their check: as the version that holds them already, or as the next.
func (s *Store) runChecked(profile, name string, folder contents, version Version) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.removedProfiles[profile] {
		return notFound(name)
	}
	h, err := s.history(profile, name)
	if err != nil {
		return err
	}
	at := h.holding(version.Hash)
	if at < 0 {
		if err := s.keep(profile, name, &h, folder, version); err != nil {
			return err
		}
		at = len(h.Versions) - 1
	}
	h.Versions[at].NotRun = false
	h.Ran = append(h.Ran, h.Versions[at].Number)
	return s.writeHistory(profile, name, h)
}
