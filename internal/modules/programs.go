package modules

import (
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
)

// A Start is the person's start of a program, on the files of the version that ran then. The program
// runs while the running version's files hash the same.
type Start struct {
	Profile string
	Module  string
	Program string
	Hash    string
}

func (s *Store) startsFile(profile, name string) string {
	return filepath.Join(s.root, profile, ".programs", name+".json")
}

// Starts maps each started program of the module to the hash of the files it was started on.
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

// EveryStart lists the starts of every profile, for a home that starts again.
func (s *Store) EveryStart() ([]Start, error) {
	paths, err := filepath.Glob(filepath.Join(s.root, "*", ".programs", "*.json"))
	if err != nil {
		return nil, err
	}
	var all []Start
	for _, path := range paths {
		profile := filepath.Base(filepath.Dir(filepath.Dir(path)))
		name := strings.TrimSuffix(filepath.Base(path), ".json")
		if !ValidName(name) {
			continue
		}
		starts, err := s.Starts(profile, name)
		if err != nil {
			return nil, err
		}
		for program, hash := range starts {
			all = append(all, Start{Profile: profile, Module: name, Program: program, Hash: hash})
		}
	}
	return all, nil
}

func writeWhole(path string, content []byte) error {
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(filepath.Dir(path), "."+filepath.Base(path)+".*")
	if err != nil {
		return err
	}
	defer os.Remove(tmp.Name())
	if _, err := tmp.Write(content); err != nil {
		tmp.Close()
		return err
	}
	if err := tmp.Close(); err != nil {
		return err
	}
	return os.Rename(tmp.Name(), path)
}
