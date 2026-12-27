package docstore

import (
	"fmt"
	"regexp"
	"sync"
	"time"
)

const (
	DefaultLimit = 100
	MaxLimit     = 1000
)

const (
	FieldCreatedAt = "created_at"
	FieldUpdatedAt = "updated_at"
)

type FieldType string

const (
	FieldString FieldType = "string"
	FieldNumber FieldType = "number"
	FieldBool   FieldType = "bool"
)

type Op string

const (
	OpEq  Op = "eq"
	OpLt  Op = "lt"
	OpLte Op = "lte"
	OpGt  Op = "gt"
	OpGte Op = "gte"
)

type FieldSpec struct {
	Name string    `json:"name"`
	Type FieldType `json:"type"`
}

type CollectionSchema struct {
	Namespace  string      `json:"namespace"`
	Collection string      `json:"collection"`
	Fields     []FieldSpec `json:"fields"`
	Text       []string    `json:"-"`
	Table      string      `json:"-"`
}

const (
	FirstRev     int64 = 1
	ExpectAbsent int64 = 0
)

var (
	namePart    = `[a-z0-9][a-z0-9_-]*`
	namespaceRe = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`^` + namePart + `/` + namePart + `$`)
	})
	collectionRe = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`^` + namePart + `$`)
	})
	fieldNameRe = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_]*$`)
	})
	tableNameRe = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`^doc_[1-9][0-9]*$`)
	})
	reservedField = map[string]bool{FieldCreatedAt: true, FieldUpdatedAt: true}
)

const (
	tablePrefix       = "doc_"
	fieldColumnPrefix = "f_"
)

func TableName(id int64) string {
	return fmt.Sprintf("%s%d", tablePrefix, id)
}

func ValidateTableName(name string) error {
	if name == "" {
		return fmt.Errorf("docstore: collection has no table; a declaration must be read from the store before it can be queried")
	}
	if !tableNameRe().MatchString(name) {
		return fmt.Errorf("docstore: %q is not a minted table name", name)
	}
	return nil
}

func FieldColumn(field string) string {
	return fieldColumnPrefix + field
}

func FieldExpression(field string) string {
	return "json_extract(body, '$." + field + "')"
}

func ColumnAffinity(t FieldType) string {
	switch t {
	case FieldNumber:
		return "NUMERIC"
	case FieldBool:
		return "INTEGER"
	default:
		return "TEXT"
	}
}

func ValidateNamespace(ns string) error {
	if ns == "" {
		return fmt.Errorf("docstore: namespace is required, as owner/name (for example core/garden)")
	}
	if !namespaceRe().MatchString(ns) {
		return fmt.Errorf("docstore: namespace %q is not owner/name, where each part is lowercase letters, digits, - or _ (for example core/garden)", ns)
	}
	return nil
}

func ValidateCollection(name string) error {
	if name == "" {
		return fmt.Errorf("docstore: collection is required")
	}
	if !collectionRe().MatchString(name) {
		return fmt.Errorf("docstore: collection %q must be lowercase letters, digits, - or _", name)
	}
	return nil
}

func (s CollectionSchema) Validate() error {
	if err := ValidateNamespace(s.Namespace); err != nil {
		return err
	}
	if err := ValidateCollection(s.Collection); err != nil {
		return err
	}
	seen := make(map[string]bool, len(s.Fields))
	for _, f := range s.Fields {
		switch {
		case f.Name == "":
			return fmt.Errorf("docstore: %s/%s declares a field with no name", s.Namespace, s.Collection)
		case reservedField[f.Name]:
			return fmt.Errorf("docstore: %s/%s declares %q, which is reserved — %s and %s are always queryable and must not be declared",
				s.Namespace, s.Collection, f.Name, FieldCreatedAt, FieldUpdatedAt)
		case !fieldNameRe().MatchString(f.Name):
			return fmt.Errorf("docstore: %s/%s declares field %q, which must start with a letter or _ and contain only letters, digits or _",
				s.Namespace, s.Collection, f.Name)
		case seen[f.Name]:
			return fmt.Errorf("docstore: %s/%s declares field %q twice", s.Namespace, s.Collection, f.Name)
		}
		switch f.Type {
		case FieldString, FieldNumber, FieldBool:
		default:
			return fmt.Errorf("docstore: %s/%s declares field %q with type %q; use %s, %s or %s",
				s.Namespace, s.Collection, f.Name, f.Type, FieldString, FieldNumber, FieldBool)
		}
		seen[f.Name] = true
	}
	clear(seen)
	for _, name := range s.Text {
		if !fieldNameRe().MatchString(name) || seen[name] {
			return fmt.Errorf("docstore: %s/%s has an invalid or repeated text field %q", s.Namespace, s.Collection, name)
		}
		seen[name] = true
	}

	return nil
}

const TimeFormat = "2006-01-02T15:04:05.000000000Z07:00"

func ParseTime(s string) (time.Time, error) {
	t, err := time.Parse(time.RFC3339, s)
	if err != nil {
		return time.Time{}, err
	}
	return t.UTC(), nil
}
