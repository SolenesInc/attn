package modules

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"syscall"
)

// FormatPath prints a module data path as a JSON list of text.
func FormatPath(path []string) string {
	encoded, _ := json.Marshal(path)
	return string(encoded)
}

// A Change puts Value at Path in a module's data, or with a nil Value removes what is there. Path
// starts with a name the module declares under [data], and each part after it is a key: a list of
// things is a keyed list, a map from each item's key to the item.
type Change struct {
	Path  []string
	Value any
}

// Tree is one module's data by top-level name. It applies a change as attn-tile's Store does, so the
// home and every app that applies the same changes hold the same data.
type Tree map[string]any

// Apply makes the change and says whether it moved anything: a put of the value already there, or a
// removal of nothing, changes nothing.
func (t Tree) Apply(change Change) bool { return set(t, change.Path, change.Value) }

// Draft is a copy of the tree in which a change to one of the names leaves the tree as it is.
func (t Tree) Draft(names []string) Tree {
	draft := maps.Clone(t)
	for _, name := range names {
		if value, ok := draft[name]; ok {
			draft[name] = copyKeyed(value)
		}
	}
	return draft
}

func copyKeyed(value any) any {
	keyed, ok := value.(map[string]any)
	if !ok {
		return value
	}
	copied := make(map[string]any, len(keyed))
	for key, item := range keyed {
		copied[key] = copyKeyed(item)
	}
	return copied
}

func set(at map[string]any, path []string, value any) bool {
	if len(path) == 0 {
		return false
	}
	first, rest := path[0], path[1:]
	if len(rest) == 0 {
		old, had := at[first]
		switch {
		case value == nil:
			delete(at, first)
			return had
		case had && reflect.DeepEqual(old, value):
			return false
		default:
			at[first] = value
			return true
		}
	}
	child, had := at[first].(map[string]any)
	if !had {
		if value == nil {
			return false
		}
		child = map[string]any{}
		at[first] = child
	}
	return set(child, rest, value)
}

// Get is the value at path, if there is one.
func (t Tree) Get(path []string) (any, bool) {
	var at any = map[string]any(t)
	for _, part := range path {
		parent, ok := at.(map[string]any)
		if !ok {
			return nil, false
		}
		if at, ok = parent[part]; !ok {
			return nil, false
		}
	}
	return at, true
}

// CheckChange refuses a change whose path does not start with a declared name that the home holds or
// has an empty key, so a refused change leaves the data as it was.
func (m Manifest) CheckChange(change Change) (Data, error) {
	if len(change.Path) == 0 {
		return Data{}, refused(CodeBadPath, "a path starts with one of the module's data names")
	}
	declared, ok := m.DataNamed(change.Path[0])
	if !ok {
		return Data{}, refused(CodeNotDeclared, "%s declares no data %q", m.Name, change.Path[0])
	}
	if declared.In != DataAtHome {
		return Data{}, refused(CodeNotAllowed, "%s keeps its data %q in the app (in = %q), where only its screens read and write it", m.Name, declared.Name, declared.In)
	}
	if slices.Contains(change.Path, "") {
		return Data{}, refused(CodeBadPath, "the path %s has an empty key", FormatPath(change.Path))
	}
	return declared, nil
}

// DecodeValue reads one JSON value, keeping numbers as written.
func DecodeValue(raw []byte) (any, error) {
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	var value any
	if err := decoder.Decode(&value); err != nil {
		return nil, refused(CodeBadValue, "the value is not JSON: %v", err)
	}
	if decoder.More() {
		return nil, refused(CodeBadValue, "the value holds more than one JSON value")
	}
	if value == nil {
		return nil, refused(CodeBadValue, "a put needs a value: remove the path instead of putting null")
	}
	return value, nil
}

// LoadSaved reads the module's saved data: one JSON file for each name declared with saved = true.
func (s *Store) LoadSaved(profile string, manifest Manifest) (Tree, error) {
	tree := Tree{}
	for _, data := range manifest.Data {
		if !data.Saved {
			continue
		}
		content, err := os.ReadFile(s.savedFile(profile, manifest.Name, data.Name))
		if errors.Is(err, fs.ErrNotExist) {
			continue
		}
		if err != nil {
			return nil, err
		}
		value, err := DecodeValue(content)
		if err != nil {
			return nil, fmt.Errorf("saved data %s of %s: %w", data.Name, manifest.Name, err)
		}
		tree[data.Name] = value
	}
	return tree, nil
}

// A SaveError says which name's value could not be written. Unrestored says that a file written
// before it could not be put back either.
type SaveError struct {
	Name       string
	Err        error
	Unrestored bool
}

func (e *SaveError) Error() string { return e.Err.Error() }

func (e *SaveError) Unwrap() error { return e.Err }

// Refusal tells the caller that nothing was saved, why, and what holds instead.
func (e *SaveError) Refusal(title, holds string) *Refusal {
	cause := e.Err.Error()
	var errno syscall.Errno
	if errors.As(e.Err, &errno) {
		cause = errno.Error()
	}
	return refused(CodeNotSaved, "Could not save %q in %s. %s. %s", e.Name, title, strings.ToUpper(cause[:1])+cause[1:], holds)
}

// Save writes the value of each top-level name whole, or removes the file of a name the tree holds
// no value for: all of them, or none.
func (s *Store) Save(profile, module string, tree Tree, names ...string) error {
	return s.save(profile, module, tree, names, nil)
}

// SaveAnd saves as Save does and then runs next. When next returns false, the files go back to what
// they held.
func (s *Store) SaveAnd(profile, module string, tree Tree, names []string, next func() bool) error {
	return s.save(profile, module, tree, names, next)
}

// savedChange is one name's file on its way to a new value: staged holds the value, and is empty for
// a removal. before holds what the file held, and is empty when there was no file.
type savedChange struct{ name, path, staged, before string }

func (s *Store) save(profile, module string, tree Tree, names []string, next func() bool) error {
	if len(names) == 0 {
		if next != nil {
			next()
		}
		return nil
	}
	changes := make([]savedChange, 0, len(names))
	defer func() {
		for _, change := range changes {
			for _, left := range []string{change.staged, change.before} {
				if left != "" {
					os.Remove(left)
				}
			}
		}
	}()
	if err := s.replaceSaved(profile, module, tree, names, next != nil, &changes); err != nil {
		return err
	}
	if next == nil || next() {
		return nil
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := putBack(changes); err != nil {
		return &SaveError{Name: names[0], Err: err, Unrestored: true}
	}
	return nil
}

func (s *Store) replaceSaved(profile, module string, tree Tree, names []string, mayGoBack bool, changes *[]savedChange) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if _, err := os.Stat(s.versions(profile, module)); !s.isShippedLocked(module) && err != nil {
		return notFound(module)
	}
	for _, name := range names {
		change, err := stageSaved(s.savedFile(profile, module, name), tree, name)
		if err != nil {
			return &SaveError{Name: name, Err: err}
		}
		*changes = append(*changes, change)
	}
	for i := range *changes {
		change := &(*changes)[i]
		var err error
		if mayGoBack || i < len(*changes)-1 {
			err = change.keepBefore()
		}
		if err == nil {
			err = change.replace()
		}
		if err != nil {
			return &SaveError{Name: change.name, Err: err, Unrestored: putBack((*changes)[:i]) != nil}
		}
	}
	return nil
}

func stageSaved(path string, tree Tree, name string) (savedChange, error) {
	change := savedChange{name: name, path: path}
	value, ok := tree[name]
	if !ok {
		return change, nil
	}
	content, err := json.MarshalIndent(value, "", "  ")
	if err != nil {
		return change, err
	}
	change.staged, err = stageFile(path, append(content, '\n'), unsettled)
	return change, err
}

func (c *savedChange) keepBefore() error {
	held, err := os.ReadFile(c.path)
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	if err == nil {
		c.before, err = stageFile(c.path, held, unsettled)
	}
	return err
}

func (c *savedChange) replace() error {
	if c.staged != "" {
		return os.Rename(c.staged, c.path)
	}
	return removeIfThere(c.path)
}

func putBack(changes []savedChange) error {
	var failed error
	for _, change := range changes {
		if change.before != "" {
			failed = errors.Join(failed, os.Rename(change.before, change.path))
		} else {
			failed = errors.Join(failed, removeIfThere(change.path))
		}
	}
	return failed
}

func removeIfThere(path string) error {
	if err := os.Remove(path); err != nil && !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	return nil
}

func (s *Store) savedFile(profile, module, name string) string {
	return filepath.Join(s.DataFolder(profile, module), name+".json")
}
