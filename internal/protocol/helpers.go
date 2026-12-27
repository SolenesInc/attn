package protocol

import (
	"strings"
	"time"
)

func TrimID[T ~string](id T) T {
	return T(strings.TrimSpace(string(id)))
}

type Timestamp string

func (t Timestamp) Time() time.Time {
	if t == "" {
		return time.Time{}
	}
	s := string(t)
	parsed, err := time.Parse(time.RFC3339Nano, s)
	if err != nil {
		parsed, err = time.Parse(time.RFC3339, s)
		if err != nil {
			return time.Time{}
		}
	}
	return parsed
}

func (t Timestamp) IsZero() bool {
	return t == "" || t.Time().IsZero()
}

func (t Timestamp) String() string {
	return string(t)
}

func NewTimestamp(t time.Time) Timestamp {
	if t.IsZero() {
		return ""
	}
	return Timestamp(t.UTC().Format(time.RFC3339Nano))
}

func TimestampNow() Timestamp {
	return NewTimestamp(time.Now())
}

func Ptr[T any](v T) *T {
	return &v
}

func Deref[T any](p *T) T {
	if p == nil {
		var zero T
		return zero
	}
	return *p
}
