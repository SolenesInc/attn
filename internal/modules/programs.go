package modules

import (
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
)

func (s *Store) startsFile(profile, name string) string {
	return filepath.Join(s.root, profile, ".programs", name+".json")
}

// Starts maps each program the person started to the hash of the files of the version that ran then.
// The program runs while the running version's files hash the same.
func (s *Store) Starts(profile, name string) (map[string]string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.starts(profile, name)
}

func (s *Store) starts(profile, name string) (map[string]string, error) {
	starts := map[string]string{}
	content, err := os.ReadFile(s.startsFile(profile, name))
	if errors.Is(err, fs.ErrNotExist) {
		return starts, nil
	}
	if err != nil {
		return nil, err
	}
	return starts, json.Unmarshal(content, &starts)
}

// SetStart records the person's start of a program on files that hash to hash, or with an empty
// hash, the person's stop.
func (s *Store) SetStart(profile, name, program, hash string) error {
	if err := knownName(name); err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	starts, err := s.starts(profile, name)
	if err != nil {
		return err
	}
	if hash == "" {
		delete(starts, program)
	} else {
		starts[program] = hash
	}
	content, err := json.MarshalIndent(starts, "", "  ")
	if err != nil {
		return err
	}
	return writeWhole(s.startsFile(profile, name), content)
}

func writeWhole(path string, content []byte) error {
	return replaceFile(path, content, func(*os.File) error { return nil })
}

// writeDurably is writeWhole for a file that a power cut must not leave empty.
func writeDurably(path string, content []byte) error {
	return replaceFile(path, content, (*os.File).Sync)
}

func replaceFile(path string, content []byte, settle func(*os.File) error) error {
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(filepath.Dir(path), "."+filepath.Base(path)+".*")
	if err != nil {
		return err
	}
	defer os.Remove(tmp.Name())
	_, err = tmp.Write(content)
	if err := errors.Join(err, settle(tmp), tmp.Close()); err != nil {
		return err
	}
	return os.Rename(tmp.Name(), path)
}
