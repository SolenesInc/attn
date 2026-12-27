package layouttree

import (
	"encoding/json"
	"os"
	"reflect"
	"testing"
)

func loadRealLayouts(t interface{ Fatalf(string, ...any) }) []Node {
	raw, err := os.ReadFile("testdata/real_layouts.json")
	if err != nil {
		t.Fatalf("reading real layouts: %v", err)
	}
	var layouts []Node
	if err := json.Unmarshal(raw, &layouts); err != nil {
		t.Fatalf("decoding real layouts: %v", err)
	}
	if len(layouts) == 0 {
		t.Fatalf("testdata/real_layouts.json holds no layouts")
	}
	return layouts
}

func TestRealLayoutsValidate(t *testing.T) {
	for i, layout := range loadRealLayouts(t) {
		if err := Validate(layout); err != nil {
			t.Fatalf("real layout %d does not validate: %v", i, err)
		}
		encoded, err := EncodeLayout(layout)
		if err != nil {
			t.Fatalf("real layout %d does not encode: %v", i, err)
		}
		decoded, err := DecodeLayout(encoded)
		if err != nil || !reflect.DeepEqual(decoded, layout) {
			t.Fatalf("real layout %d changed across encode and decode: %v\n got: %+v\nwant: %+v", i, err, decoded, layout)
		}
	}
}
