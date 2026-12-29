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

type Start struct {
	Hash string `json:"hash"`
}

func (s Source) StartOf(program Program) Start {
	return Start{Hash: s.ProgramHash(program)}
}

func (s Source) Keeps(program Program, start Start) bool {
	return start.Hash == s.ProgramHash(program)
}

// Starts is each program the person started, as they started it. It runs while the running version
// keeps that start.
func (s *Store) Starts(profile, name string) (map[string]Start, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.starts(profile, name)
}

func (s *Store) starts(profile, name string) (map[string]Start, error) {
	starts := map[string]Start{}
	content, err := os.ReadFile(s.startsFile(profile, name))
	if errors.Is(err, fs.ErrNotExist) {
		return starts, nil
	}
	if err != nil {
		return nil, err
	}
	if err := json.Unmarshal(content, &starts); err != nil {
		return nil, err
	}
	return starts, nil
}

func (s *Store) writeStarts(profile, name string, starts map[string]Start) error {
	content, err := json.MarshalIndent(starts, "", "  ")
	if err != nil {
		return err
	}
	return writeWhole(s.startsFile(profile, name), content)
}

// SetStart records the person's start of a program, or with no start, the person's stop.
func (s *Store) SetStart(profile, name, program string, start *Start) error {
	if err := knownName(name); err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	starts, err := s.starts(profile, name)
	if err != nil {
		return err
	}
	if start == nil {
		delete(starts, program)
	} else {
		starts[program] = *start
	}
	return s.writeStarts(profile, name, starts)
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
