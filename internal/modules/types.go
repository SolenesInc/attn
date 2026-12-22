package modules

import (
	"bytes"
	"encoding/json"
	"fmt"
	"maps"
	"math"
	"slices"
	"strconv"
	"strings"
)

type TypeKind string

const (
	TypeString  TypeKind = "string"
	TypeInteger TypeKind = "integer"
	TypeNumber  TypeKind = "number"
	TypeBoolean TypeKind = "boolean"
	TypeList    TypeKind = "list"
	TypeTable   TypeKind = "table"
)

type Type struct {
	Kind   TypeKind
	Of     *Type
	Fields []Field
}

type Field struct {
	Name     string
	Optional bool
	Type     Type
}

const typeForms = `"string", "integer", "number", "boolean", a list such as ["string"], or a table of names to types`

func parseType(at string, raw any) (Type, []string) {
	switch declared := raw.(type) {
	case string:
		switch kind := TypeKind(declared); kind {
		case TypeString, TypeInteger, TypeNumber, TypeBoolean:
			return Type{Kind: kind}, nil
		}
		return Type{}, []string{fmt.Sprintf("%s: %q is not a type; a type is %s", at, declared, typeForms)}
	case []any:
		if len(declared) != 1 {
			return Type{}, []string{fmt.Sprintf("%s: a list type holds the one type of its items, such as [\"string\"]", at)}
		}
		of, problems := parseType(at+"[]", declared[0])
		return Type{Kind: TypeList, Of: &of}, problems
	case []map[string]any:
		if len(declared) != 1 {
			return Type{}, []string{fmt.Sprintf("%s: a list type holds the one type of its items, such as [{ id = \"string\" }]", at)}
		}
		of, problems := parseType(at+"[]", declared[0])
		return Type{Kind: TypeList, Of: &of}, problems
	case map[string]any:
		return parseTable(at, declared)
	}
	return Type{}, []string{fmt.Sprintf("%s: %v is not a type; a type is %s", at, raw, typeForms)}
}

func parseTable(at string, declared map[string]any) (Type, []string) {
	table := Type{Kind: TypeTable}
	var problems []string
	for _, key := range sortedKeys(declared) {
		name, optional := strings.CutSuffix(key, "?")
		if name == "" {
			problems = append(problems, fmt.Sprintf("%s: a field needs a name", at))
			continue
		}
		if _, twice := declared[name]; optional && twice {
			problems = append(problems, fmt.Sprintf("%s: give %s or %s?, not both", at, name, name))
			continue
		}
		of, bad := parseType(at+"."+name, declared[key])
		problems = append(problems, bad...)
		table.Fields = append(table.Fields, Field{Name: name, Optional: optional, Type: of})
	}
	return table, problems
}

func (t Type) Declared() any {
	switch t.Kind {
	case TypeList:
		return []any{t.Of.Declared()}
	case TypeTable:
		fields := map[string]any{}
		for _, field := range t.Fields {
			fields[field.written()] = field.Type.Declared()
		}
		return fields
	}
	return string(t.Kind)
}

func (f Field) written() string {
	if f.Optional {
		return f.Name + "?"
	}
	return f.Name
}

func (t Type) noun() string {
	switch t.Kind {
	case TypeInteger:
		return "an integer"
	case TypeList:
		return "a list"
	}
	return "a " + string(t.Kind)
}

func (t Type) WithLuauEmptyLists(value any) any {
	switch given := value.(type) {
	case []any:
		if t.Kind == TypeList {
			for i, item := range given {
				given[i] = t.Of.WithLuauEmptyLists(item)
			}
		}
	case map[string]any:
		if t.Kind == TypeList && len(given) == 0 {
			return []any{}
		}
		for _, field := range t.Fields {
			if item, has := given[field.Name]; has {
				given[field.Name] = field.Type.WithLuauEmptyLists(item)
			}
		}
	}
	return value
}

func (t Type) CheckJSON(at string, raw []byte) error {
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	var value any
	if err := decoder.Decode(&value); err != nil {
		return err
	}
	return t.Check(at, value)
}

func (t Type) Check(at string, value any) error {
	switch t.Kind {
	case TypeList:
		items, ok := value.([]any)
		if !ok {
			return t.mismatch(at, value)
		}
		for i, item := range items {
			if err := t.Of.Check(fmt.Sprintf("%s[%d]", at, i), item); err != nil {
				return err
			}
		}
		return nil
	case TypeTable:
		return t.checkTable(at, value)
	}
	if !t.holds(value) {
		return t.mismatch(at, value)
	}
	return nil
}

func (t Type) checkTable(at string, value any) error {
	fields, ok := value.(map[string]any)
	if !ok {
		return t.mismatch(at, value)
	}
	var names []string
	for _, field := range t.Fields {
		names = append(names, field.written())
		given, has := fields[field.Name]
		if !has {
			if field.Optional {
				continue
			}
			return refused(CodeBadValue, "%s.%s is missing; it must be %s", at, field.Name, field.Type.noun())
		}
		if err := field.Type.Check(at+"."+field.Name, given); err != nil {
			return err
		}
	}
	for _, name := range slices.Sorted(maps.Keys(fields)) {
		if slices.ContainsFunc(t.Fields, func(f Field) bool { return f.Name == name }) {
			continue
		}
		if len(names) == 0 {
			return refused(CodeBadValue, "%s.%s is not declared; %s takes no fields", at, name, at)
		}
		return refused(CodeBadValue, "%s.%s is not declared; %s takes %s", at, name, at, strings.Join(names, ", "))
	}
	return nil
}

func (t Type) mismatch(at string, value any) error {
	return refused(CodeBadValue, "%s must be %s, not %s", at, t.noun(), jsonNoun(value))
}

func (t Type) holds(value any) bool {
	switch t.Kind {
	case TypeString:
		_, ok := value.(string)
		return ok
	case TypeBoolean:
		_, ok := value.(bool)
		return ok
	case TypeNumber:
		_, ok := numberOf(value)
		return ok
	case TypeInteger:
		number, ok := numberOf(value)
		return ok && number == math.Trunc(number)
	}
	return false
}

func numberOf(value any) (float64, bool) {
	switch number := value.(type) {
	case float64:
		return number, true
	case json.Number:
		parsed, err := number.Float64()
		return parsed, err == nil
	}
	return 0, false
}

func jsonNoun(value any) string {
	if number, ok := numberOf(value); ok {
		return "the number " + strconv.FormatFloat(number, 'g', -1, 64)
	}
	switch value.(type) {
	case nil:
		return "null"
	case string:
		return "a string"
	case bool:
		return "a boolean"
	case []any:
		return "a list"
	}
	return "a table"
}
