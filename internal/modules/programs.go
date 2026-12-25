package modules

import (
	"encoding/json"
	"errors"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"slices"
)

func (s *Store) startsFile(profile, name string) string {
	return filepath.Join(s.root, profile, ".programs", name+".json")
}

type Start struct {
	Hash     string `json:"hash"`
	Commands Labels `json:"commands"`
}

func (st *Start) UnmarshalJSON(raw []byte) error {
	var hashAlone string
	if json.Unmarshal(raw, &hashAlone) == nil {
		*st = Start{Hash: hashAlone}
		return nil
	}
	type start Start
	return json.Unmarshal(raw, (*start)(st))
}

type Label struct {
	Effect Effect   `json:"effect"`
	Allow  []Caller `json:"allow"`
}

type Labels map[string]Label

var unknownCommand = Label{Effect: EffectAct, Allow: []Caller{CallerPerson}}

func (l Labels) Cover(command Command) bool {
	label, known := l[command.Name]
	if !known {
		label = unknownCommand
	}
	return command.Effect == label.Effect &&
		!slices.ContainsFunc(command.Allow, func(c Caller) bool { return !slices.Contains(label.Allow, c) })
}

func (m Manifest) Labels(program string) Labels {
	labels := Labels{}
	for _, command := range m.Commands {
		if command.Program == program {
			labels[command.Name] = Label{Effect: command.Effect, Allow: command.Allow}
		}
	}
	return labels
}

func (s Source) StartOf(program Program) Start {
	return Start{Hash: s.ProgramHash(program), Commands: s.Manifest.Labels(program.Name)}
}

func (s Source) Keeps(program Program, start Start) bool {
	if start.Hash != s.ProgramHash(program) {
		return false
	}
	return !slices.ContainsFunc(s.Manifest.Commands, func(c Command) bool {
		return c.Program == program.Name && !start.Commands.Cover(c)
	})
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
	return starts, s.labelStarts(profile, name, starts)
}

func (s *Store) labelStarts(profile, name string, starts map[string]Start) error {
	unlabeled := func(st Start) bool { return st.Commands == nil }
	if !slices.ContainsFunc(slices.Collect(maps.Values(starts)), unlabeled) {
		return nil
	}
	source, err := s.running(profile, name)
	if err != nil {
		return nil
	}
	labeled := false
	for _, program := range source.Manifest.Programs {
		if start, ok := starts[program.Name]; ok && unlabeled(start) && start.Hash == source.ProgramHash(program) {
			starts[program.Name], labeled = source.StartOf(program), true
		}
	}
	if !labeled {
		return nil
	}
	return s.writeStarts(profile, name, starts)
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
	return replaceFile(path, content, unsettled)
}

func unsettled(*os.File) error { return nil }

// writeDurably is writeWhole for a file that a power cut must not leave empty.
func writeDurably(path string, content []byte) error {
	return replaceFile(path, content, (*os.File).Sync)
}

func replaceFile(path string, content []byte, settle func(*os.File) error) error {
	staged, err := stageFile(path, content, settle)
	if err != nil {
		return err
	}
	defer os.Remove(staged)
	return os.Rename(staged, path)
}

// stageFile writes content beside path, for a rename to put in its place.
func stageFile(path string, content []byte, settle func(*os.File) error) (string, error) {
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return "", err
	}
	tmp, err := os.CreateTemp(filepath.Dir(path), "."+filepath.Base(path)+".*")
	if err != nil {
		return "", err
	}
	_, err = tmp.Write(content)
	if err := errors.Join(err, settle(tmp), tmp.Close()); err != nil {
		os.Remove(tmp.Name())
		return "", err
	}
	return tmp.Name(), nil
}
