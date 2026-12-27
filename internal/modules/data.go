package modules

import (
	"reflect"
)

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
