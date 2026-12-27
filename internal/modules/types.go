package modules

import (
	"fmt"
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
