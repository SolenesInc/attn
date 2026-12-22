package modules

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"reflect"
	"slices"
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

// Save writes the value of one top-level name whole, replacing its file at once, or removes the file
// when the tree holds no such value.
func (s *Store) Save(profile, module string, tree Tree, name string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if _, err := os.Stat(s.versions(profile, module)); !s.isShippedLocked(module) && err != nil {
		return notFound(module)
	}
	path := s.savedFile(profile, module, name)
	value, ok := tree[name]
	if !ok {
		if err := os.Remove(path); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		return nil
	}
	content, err := json.MarshalIndent(value, "", "  ")
	if err != nil {
		return err
	}
	return writeWhole(path, append(content, '\n'))
}

func (s *Store) savedFile(profile, module, name string) string {
	return filepath.Join(s.DataFolder(profile, module), name+".json")
}
