package claudesdk

import (
	"bytes"
	"encoding/json"
	"fmt"
)

// Opt is an optional value that keeps "absent" apart from the zero value, as a TypeScript optional property does.
// Fields of type Opt use the omitzero tag, so an absent value leaves the JSON object.
type Opt[T any] struct {
	value T
	set   bool
}

func Value[T any](v T) Opt[T] { return Opt[T]{value: v, set: true} }

func (o Opt[T]) Get() (T, bool) { return o.value, o.set }

func (o Opt[T]) Or(fallback T) T {
	if o.set {
		return o.value
	}
	return fallback
}

func (o Opt[T]) IsZero() bool { return !o.set }

func (o Opt[T]) MarshalJSON() ([]byte, error) { return json.Marshal(o.value) }

func (o *Opt[T]) UnmarshalJSON(b []byte) error {
	o.set = true
	return json.Unmarshal(b, &o.value)
}

// Null is a value that can also be JSON null and absent, as a TypeScript "T | null" optional property.
type Null[T any] struct {
	value T
	state nullState
}

type nullState uint8

const (
	nullAbsent nullState = iota
	nullNull
	nullSet
)

// Nil is the JSON null.
func Nil[T any]() Null[T] { return Null[T]{state: nullNull} }

func Some[T any](v T) Null[T] { return Null[T]{value: v, state: nullSet} }

// Get returns the value and whether there is one: false for null and for absent.
func (n Null[T]) Get() (T, bool) { return n.value, n.state == nullSet }

func (n Null[T]) IsNull() bool { return n.state == nullNull }

func (n Null[T]) IsZero() bool { return n.state == nullAbsent }

func (n Null[T]) MarshalJSON() ([]byte, error) {
	if n.state != nullSet {
		return []byte("null"), nil
	}
	return json.Marshal(n.value)
}

func (n *Null[T]) UnmarshalJSON(b []byte) error {
	if bytes.Equal(bytes.TrimSpace(b), []byte("null")) {
		*n = Nil[T]()
		return nil
	}
	n.state = nullSet
	return json.Unmarshal(b, &n.value)
}

// Record is a TypeScript Record: a JSON object whose keys keep the order the caller gave them, because the SDK
// writes some records into argv as JSON text and walks others in insertion order.
type Record[V any] []Field[V]

type Field[V any] struct {
	Key   string
	Value V
}

func (r Record[V]) Get(key string) (V, bool) {
	for _, f := range r {
		if f.Key == key {
			return f.Value, true
		}
	}
	var zero V
	return zero, false
}

func (r Record[V]) MarshalJSON() ([]byte, error) {
	var b bytes.Buffer
	b.WriteByte('{')
	for i, f := range r {
		if i > 0 {
			b.WriteByte(',')
		}
		key, err := json.Marshal(f.Key)
		if err != nil {
			return nil, err
		}
		value, err := json.Marshal(f.Value)
		if err != nil {
			return nil, err
		}
		b.Write(key)
		b.WriteByte(':')
		b.Write(value)
	}
	b.WriteByte('}')
	return b.Bytes(), nil
}

func (r *Record[V]) UnmarshalJSON(b []byte) error {
	dec := json.NewDecoder(bytes.NewReader(b))
	start, err := dec.Token()
	if err != nil {
		return err
	}
	if start != json.Delim('{') {
		return fmt.Errorf("claudesdk: a record is a JSON object, not %v", start)
	}
	out := Record[V]{}
	for dec.More() {
		key, err := dec.Token()
		if err != nil {
			return err
		}
		var v V
		if err := dec.Decode(&v); err != nil {
			return err
		}
		out = append(out, Field[V]{Key: key.(string), Value: v})
	}
	*r = out
	return nil
}
