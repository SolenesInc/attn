package daemon

import (
	"reflect"
	"regexp"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/viewlang/catalog"
)

func TestTheViewReferenceNamesEveryFieldOfEachDataSet(t *testing.T) {
	shapes := map[string]reflect.Type{
		"sessions":      reflect.TypeFor[sessionsSet](),
		"pull-requests": reflect.TypeFor[pullRequestsSet](),
		"asks":          reflect.TypeFor[asksSet](),
		"seeds":         reflect.TypeFor[seedsSet](),
		"app":           reflect.TypeFor[appSet](),
	}
	quoted := regexp.MustCompile("`([a-z_-]+)`")
	fieldsOf := map[string]string{}
	for _, set := range catalog.DataSets {
		fieldsOf[set.Name] = set.Fields
	}
	for _, set := range catalog.DataSets {
		shape, ok := shapes[set.Name]
		if !ok {
			t.Errorf("no shape for the data set %s", set.Name)
			continue
		}
		named := map[string]bool{}
		for _, m := range quoted.FindAllStringSubmatch(set.Fields, -1) {
			named[m[1]] = true
			for _, row := range quoted.FindAllStringSubmatch(fieldsOf[m[1]], -1) {
				named[row[1]] = true
			}
		}
		for _, field := range jsonFields(shape) {
			if !named[field] {
				t.Errorf("the %s data set's field %q is not named in its catalog entry", set.Name, field)
			}
		}
	}
}

func jsonFields(shape reflect.Type) []string {
	for shape.Kind() == reflect.Slice || shape.Kind() == reflect.Pointer {
		shape = shape.Elem()
	}
	if shape.Kind() != reflect.Struct {
		return nil
	}
	var fields []string
	for field := range shape.Fields() {
		name, _, _ := strings.Cut(field.Tag.Get("json"), ",")
		if name != "" && name != "-" {
			fields = append(fields, name)
		}
		fields = append(fields, jsonFields(field.Type)...)
	}
	return fields
}
