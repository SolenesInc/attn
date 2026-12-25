package modules

import (
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/BurntSushi/toml"
)

// MaxCopyBytes bounds the files of one pull or push, which cross to the caller's machine in one
// message (protocol.MaxSocketFrameBytes, 8 MiB, carries 6 MiB as base64).
// Measured 2026-12-22: the largest module in use, messages, is 459,996 bytes in 39 files; Glance is
// 187,685 bytes and the largest built-in, sessions, 105,624.
const MaxCopyBytes = 4 << 20

// pullRecord is the file a pull leaves beside the module's files. Its name starts with a dot, so it
// is no part of the module.
const pullRecord = ".attn-pull"

// Pulled is what a pull records: the module, and the hash of the files the module had then.
type Pulled struct {
	Hash   string `json:"hash"`
	Module string `json:"module"`
}

// A Copy is a module's files in a folder outside the store, on any machine. Pulled is nil for a
// folder no pull wrote, such as a module kept in a repository.
type Copy struct {
	Files       Files
	Executables map[string]bool
	Pulled      *Pulled
}

func (c Copy) contents() contents { return contents{Files: c.Files, Executables: c.Executables} }

// Record is what the copy's folder records once the module holds the copy's files.
func (c Copy) Record(module string) Pulled { return Pulled{Module: module, Hash: c.contents().hash()} }

func tooLarge(size, limit int64) *Refusal {
	return refused(CodeTooLarge, "the module's files hold %d bytes, more than the %d a pull or a push carries; keep a large file that a program needs in the folder {attn module files} prints", size, limit)
}

// ReadCopy reads the module files in dir, and what a pull recorded there.
func ReadCopy(dir string) (Copy, error) {
	if !isFolder(dir) {
		return Copy{}, refused(CodeNotFound, "no folder is at %s", dir)
	}
	read, err := readFolderWithin(dir, MaxCopyBytes)
	if err != nil {
		return Copy{}, err
	}
	c := Copy{Files: read.Files, Executables: read.Executables}
	record, err := os.ReadFile(filepath.Join(dir, pullRecord))
	if errors.Is(err, fs.ErrNotExist) {
		return c, nil
	}
	if err == nil {
		err = json.Unmarshal(record, &c.Pulled)
	}
	if err != nil {
		return Copy{}, refusedFor(CodeBadFolder, "", "; ", []Problem{{File: pullRecord, Text: "attn cannot read what the pull recorded: " + err.Error()}})
	}
	return c, nil
}

// WriteCopy writes a pulled module into dir, which is new or empty, so it never writes over a copy
// someone changed.
func WriteCopy(dir string, c Copy) error {
	entries, err := os.ReadDir(dir)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	if len(entries) > 0 {
		return refused(CodeExists, "%s is not empty, so attn wrote nothing", dir)
	}
	if err := writeFolder(dir, contents{}, c.contents()); err != nil {
		return err
	}
	return RecordPull(dir, *c.Pulled)
}

// RecordPull records in dir the files the module has now.
func RecordPull(dir string, pulled Pulled) error {
	record, err := json.Marshal(pulled)
	if err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(dir, pullRecord), append(record, '\n'), 0o644)
}

// ModuleName is the name module.toml gives the copy, checked before anything uses it as a path.
func (c Copy) ModuleName() (string, error) {
	content, ok := c.Files[ManifestName]
	if !ok {
		return "", badManifest(inManifest([]string{"the folder has none"}))
	}
	var named struct {
		Name string `toml:"name"`
	}
	if _, err := toml.Decode(string(content), &named); err != nil {
		return "", badManifest([]Problem{badTOML(err)})
	}
	name := strings.TrimSpace(named.Name)
	return name, refuseBadName(name)
}

// Pull is a copy of the module's folder, or of the version that runs when it has no folder.
func (s *Store) Pull(profile, name string) (Copy, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return Copy{}, err
	}
	h, err := s.history(profile, name)
	if err != nil {
		return Copy{}, err
	}
	now, err := s.presentFiles(profile, name, h)
	if err != nil {
		return Copy{}, err
	}
	size := int64(0)
	for _, content := range now.Files {
		size += int64(len(content))
	}
	if size > MaxCopyBytes {
		return Copy{}, tooLarge(size, MaxCopyBytes)
	}
	pulled := Copy{Files: now.Files, Executables: now.Executables}
	record := pulled.Record(name)
	pulled.Pulled = &record
	return pulled, nil
}

func (s *Store) presentFiles(profile, name string, h history) (contents, error) {
	if folder := s.Folder(profile, name); isFolder(folder) {
		return readFolder(folder)
	}
	if h.running() == 0 && !s.isShippedLocked(name) {
		return contents{}, notFound(name)
	}
	return s.versionContents(profile, name, h, h.running())
}

// Push makes the module's folder hold exactly the copy's files, and runs them. It checks them first:
// a problem, or a module that changed since the copy was pulled, changes nothing. Files the same as
// an earlier version make that version run again. The turns of one module must not overlap, as for
// Take.
func (s *Store) Push(profile, name string, c Copy, by Maker, check Check, now time.Time) (Taken, error) {
	if c.Pulled != nil && c.Pulled.Module != name {
		return Taken{}, badManifest(inManifest([]string{"name is \"" + name + "\", but this folder was pulled from " + c.Pulled.Module + ": put the name back, or delete " + pullRecord + " to push the folder as " + name}))
	}
	version := Version{Hash: c.contents().hash(), MadeBy: by, AppliedAt: now.UTC()}
	ranBefore, err := s.pushable(profile, name, version.Hash, c.Pulled)
	if err != nil {
		return Taken{}, err
	}
	manifest, err := parseRunnable(name, c.Files)
	if err != nil {
		return Taken{}, err
	}
	if !ranBefore {
		if err := s.checkScripts(profile, name, c.contents(), manifest, check); err != nil {
			return Taken{}, err
		}
	}
	var pushed Taken
	_, err = s.switchTo(profile, manifest, func() (bool, error) {
		pushed, err = s.runPushed(profile, name, c, version, now)
		return pushed.Ran, err
	})
	return pushed, err
}

// pushable refuses a stale copy, and says whether a version that ran holds the files that hash to
// hash.
func (s *Store) pushable(profile, name, hash string, pulled *Pulled) (ranBefore bool, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.access(name); err != nil {
		return false, err
	}
	h, err := s.history(profile, name)
	if err != nil {
		return false, err
	}
	number, held := s.versionHolding(name, h, hash)
	version, _ := h.version(number)
	return held && !version.NotRun, s.refuseStale(profile, name, h, hash, pulled)
}

func (s *Store) versionHolding(name string, h history, hash string) (number int, held bool) {
	if shipped, ok := s.shippedLocked(name); ok && shipped.hash == hash {
		return 0, true
	}
	if at := h.holding(hash); at >= 0 {
		return h.Versions[at].Number, true
	}
	return 0, false
}

// refuseStale refuses a copy pulled from files the module no longer has, unless the module already
// holds the copy's own, as when the answer to a push was lost.
func (s *Store) refuseStale(profile, name string, h history, hash string, pulled *Pulled) error {
	if pulled == nil {
		return nil
	}
	present, err := s.presentFiles(profile, name, h)
	if err != nil {
		return err
	}
	if now := present.hash(); now != pulled.Hash && now != hash {
		return refused(CodeStalePull, "%s changed since this folder was pulled, so nothing was pushed", name)
	}
	return nil
}

func (s *Store) runPushed(profile, name string, c Copy, version Version, now time.Time) (taken Taken, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.removedProfiles[profile] {
		return Taken{}, notFound(name)
	}
	h, err := s.history(profile, name)
	if err != nil {
		return Taken{}, err
	}
	if err := s.refuseStale(profile, name, h, version.Hash, c.Pulled); err != nil {
		return Taken{}, err
	}
	present, err := replaceable(s.Folder(profile, name), c.contents())
	if err != nil {
		return Taken{}, err
	}
	if present.hash() != version.Hash {
		newest := h.newest()
		if err := s.keepHeld(profile, name, &h, present, now); err != nil {
			return Taken{}, err
		}
		if h.newest() > newest {
			taken.Kept = h.newest()
		}
	}
	number, held := s.versionHolding(name, h, version.Hash)
	if !held {
		if err := s.keep(profile, name, &h, c.contents(), version); err != nil {
			return Taken{}, err
		}
		number, taken.Made = h.newest(), true
	}
	if at := h.holding(version.Hash); number > 0 {
		h.Versions[at].NotRun = false
	}
	before := h.running()
	if number != before {
		h.Ran = append(h.Ran, number)
	}
	err = s.writeVersion(profile, name, &h, number, now)
	after, readErr := s.history(profile, name)
	taken.Ran = readErr == nil && after.running() != before
	if err != nil {
		return taken, err
	}
	key := moduleKey{profile, name}
	taken.ProblemsChanged = len(s.found[key].problems) > 0
	s.found[key] = foundFolder{hash: version.Hash}
	taken.Module, err = s.module(profile, name)
	return taken, err
}
