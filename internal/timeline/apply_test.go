package timeline_test

import (
	"encoding/json"
	"fmt"
)

// apply applies a load's operations to a timeline held as plain JSON, refusing what the app's Chat::apply refuses:
// a path that names nothing, an append to what is not a string, a splice out of range.
func apply(root map[string]any, ops []any) error {
	for _, raw := range ops {
		op, ok := raw.([]any)
		if !ok || len(op) < 2 {
			return fmt.Errorf("not an op: %v", raw)
		}
		kind, _ := op[0].(string)
		path, ok := op[1].([]any)
		if !ok || len(path) == 0 {
			return fmt.Errorf("op without a path: %v", raw)
		}
		if err := applyAt(root, kind, path, op[2:]); err != nil {
			return fmt.Errorf("%v: %w", raw, err)
		}
	}
	return nil
}

func applyAt(root any, kind string, path []any, args []any) error {
	if kind == "p" {
		parent, key, err := walk(root, path)
		if err != nil {
			return err
		}
		array, ok := get(parent, key).([]any)
		if !ok || len(args) != 3 {
			return fmt.Errorf("splice of what is not an array")
		}
		at, deleted, items := index(args[0]), index(args[1]), args[2]
		list, ok := items.([]any)
		if at < 0 || deleted < 0 || at+deleted > len(array) || !ok {
			return fmt.Errorf("splice out of range")
		}
		spliced := append(append(append([]any{}, array[:at]...), list...), array[at+deleted:]...)
		return put(parent, key, spliced)
	}
	parent, key, err := walk(root, path)
	if err != nil {
		return err
	}
	switch kind {
	case "s":
		if len(args) != 1 {
			return fmt.Errorf("set without a value")
		}
		return put(parent, key, args[0])
	case "d":
		object, ok := parent.(map[string]any)
		name, isName := key.(string)
		if !ok || !isName {
			return fmt.Errorf("delete of what is not a key")
		}
		delete(object, name)
		return nil
	case "a":
		held, ok := get(parent, key).(string)
		text, isText := args[0].(string)
		if !ok || !isText {
			return fmt.Errorf("append to what is not a string")
		}
		return put(parent, key, held+text)
	}
	return fmt.Errorf("unknown op %q", kind)
}

func walk(root any, path []any) (any, any, error) {
	at := root
	for _, segment := range path[:len(path)-1] {
		next := get(at, segment)
		if next == nil {
			return nil, nil, fmt.Errorf("path names nothing at %v", segment)
		}
		at = next
	}
	return at, path[len(path)-1], nil
}

func get(container, key any) any {
	switch c := container.(type) {
	case map[string]any:
		name, _ := key.(string)
		return c[name]
	case []any:
		i := index(key)
		if i >= 0 && i < len(c) {
			return c[i]
		}
	}
	return nil
}

func put(container, key, value any) error {
	switch c := container.(type) {
	case map[string]any:
		name, ok := key.(string)
		if !ok {
			return fmt.Errorf("index into an object")
		}
		c[name] = value
		return nil
	case []any:
		i := index(key)
		if i < 0 || i >= len(c) {
			return fmt.Errorf("index %v out of range", key)
		}
		c[i] = value
		return nil
	}
	return fmt.Errorf("path into what is neither object nor array")
}

func index(v any) int {
	switch n := v.(type) {
	case float64:
		return int(n)
	case int:
		return n
	case json.Number:
		i, _ := n.Int64()
		return int(i)
	}
	return -1
}

// plain is v as JSON decodes it.
func plain(v any) any {
	raw, err := json.Marshal(v)
	if err != nil {
		panic(err)
	}
	var out any
	if err := json.Unmarshal(raw, &out); err != nil {
		panic(err)
	}
	return out
}
