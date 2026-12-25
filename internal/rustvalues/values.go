// Package rustvalues prints what Go answers, for the Rust daemon's tests to compare with.
package rustvalues

import (
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"reflect"
	"strings"
	"testing"
	"time"
)

var update = flag.Bool("update", false, "rewrite the values that the tests under rust/ read")

func Matches(t *testing.T, path string, values any) {
	t.Helper()
	var printed bytes.Buffer
	encoder := json.NewEncoder(&printed)
	encoder.SetEscapeHTML(false)
	encoder.SetIndent("", " ")
	if err := encoder.Encode(values); err != nil {
		t.Fatal(err)
	}
	if *update {
		if err := os.WriteFile(path, printed.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	stored, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(stored, printed.Bytes()) {
		t.Errorf("Go answers otherwise than %s says. Run this test with -update, then make the Rust agree\n%s", path, firstDifference(stored, printed.Bytes()))
	}
}

// go test broke a 2.8 KB line of steps.json in two and printed the halves apart (2026-12-24).
const shownAroundDifference = 200

func firstDifference(stored, printed []byte) string {
	same := 0
	for same < min(len(stored), len(printed)) && stored[same] == printed[same] {
		same++
	}
	around := func(text []byte) string {
		start := bytes.LastIndexByte(text[:same], '\n') + 1
		rest, _, _ := bytes.Cut(text[same:], []byte("\n"))
		shown := text[max(start, same-shownAroundDifference) : same+min(len(rest), shownAroundDifference)]
		return strings.ToValidUTF8(string(shown), "")
	}
	return fmt.Sprintf("line %d\nstored: %s\nGo now: %s", bytes.Count(stored[:same], []byte("\n"))+1, around(stored), around(printed))
}

// Fill gives every field a value, or with whole false only the lists that the schema requires. A field of any type gets
// anything.
func Fill(value reflect.Value, whole bool, anything any) {
	if value.Type() == reflect.TypeFor[json.RawMessage]() {
		value.SetBytes([]byte(`{"n":[1,"x"]}`))
		return
	}
	switch value.Kind() {
	case reflect.Struct:
		if value.Type() == reflect.TypeFor[time.Time]() {
			value.Set(reflect.ValueOf(time.Date(2026, 1, 2, 3, 4, 5, 60, time.UTC)))
			return
		}
		for i := range value.NumField() {
			if whole || !strings.Contains(value.Type().Field(i).Tag.Get("json"), "omit") {
				Fill(value.Field(i), whole, anything)
			}
		}
	case reflect.Pointer:
		value.Set(reflect.New(value.Type().Elem()))
		Fill(value.Elem(), whole, anything)
	case reflect.Slice:
		value.Set(reflect.MakeSlice(value.Type(), 0, 1))
		if whole {
			item := reflect.New(value.Type().Elem()).Elem()
			Fill(item, true, anything)
			value.Set(reflect.Append(value, item))
		}
	case reflect.Map:
		value.Set(reflect.MakeMap(value.Type()))
		if whole {
			item := reflect.New(value.Type().Elem()).Elem()
			Fill(item, true, anything)
			value.SetMapIndex(reflect.ValueOf("<k>").Convert(value.Type().Key()), item)
		}
	case reflect.Interface:
		value.Set(reflect.ValueOf(anything))
	case reflect.String:
		if whole {
			value.SetString("a <b> & é" + string(rune(0x2028)))
		}
	case reflect.Int, reflect.Int64, reflect.Int32:
		if whole {
			value.SetInt(-7)
		}
	case reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64:
		if whole {
			value.SetUint(7)
		}
	case reflect.Float64:
		if whole {
			value.SetFloat(1.5e-7)
		}
	case reflect.Bool:
		value.SetBool(whole)
	default:
		panic("no value for a " + value.Kind().String())
	}
}
