package machinename

import (
	"encoding/json"
	"errors"
	"os"
	"slices"
	"testing"
)

type table struct {
	Machines []struct {
		ID   string `json:"id"`
		Name string `json:"name"`
		Home bool   `json:"home"`
	} `json:"machines"`
	Names     []nameCase `json:"names"`
	Addresses []nameCase `json:"addresses"`
}

type nameCase struct {
	Text    string   `json:"text"`
	Machine string   `json:"machine"`
	Rest    string   `json:"rest"`
	Shared  []string `json:"shared"`
	Unknown bool     `json:"unknown"`
	Plain   bool     `json:"plain"`
}

func loadTable(t *testing.T) (table, []Machine) {
	raw, err := os.ReadFile("testdata/names.json")
	if err != nil {
		t.Fatal(err)
	}
	var tab table
	if err := json.Unmarshal(raw, &tab); err != nil {
		t.Fatal(err)
	}
	machines := make([]Machine, len(tab.Machines))
	for i, m := range tab.Machines {
		machines[i] = Machine{ID: m.ID, Name: m.Name, Home: m.Home}
	}
	return tab, machines
}

func checkOutcome(t *testing.T, c nameCase, got Machine, err error) {
	t.Helper()
	var unknown *Unknown
	var shared *Shared
	switch {
	case c.Unknown:
		if !errors.As(err, &unknown) {
			t.Fatalf("%q: got %v, %v; want an unknown machine", c.Text, got, err)
		}
		if !slices.Contains(unknown.Names, "home") || !slices.Contains(unknown.Names, "Studio") {
			t.Fatalf("%q: the refusal names %v; want every machine", c.Text, unknown.Names)
		}
	case c.Shared != nil:
		if !errors.As(err, &shared) || !slices.Equal(shared.IDs, c.Shared) {
			t.Fatalf("%q: got %v, %v; want shared by %v", c.Text, got, err, c.Shared)
		}
	default:
		if err != nil || got.ID != c.Machine {
			t.Fatalf("%q: got %v, %v; want %s", c.Text, got, err, c.Machine)
		}
	}
}

func TestNames(t *testing.T) {
	tab, machines := loadTable(t)
	for _, c := range tab.Names {
		got, err := Read(c.Text, machines)
		checkOutcome(t, c, got, err)
	}
}

func TestMachinePaths(t *testing.T) {
	tab, machines := loadTable(t)
	for _, c := range tab.Addresses {
		got, ok, err := ReadPath(c.Text, machines)
		if c.Plain {
			if ok || err != nil {
				t.Fatalf("%q: read as a machine path on %v (%v); want plain text", c.Text, got.Machine, err)
			}
			continue
		}
		if !ok {
			t.Fatalf("%q: not read as a machine path", c.Text)
		}
		checkOutcome(t, c, got.Machine, err)
		if err == nil && got.Rest != c.Rest {
			t.Fatalf("%q: rest %q, want %q", c.Text, got.Rest, c.Rest)
		}
	}
}

func TestReadPathTildePaths(t *testing.T) {
	_, machines := loadTable(t)
	cases := []struct {
		text    string
		wantOK  bool
		machine string
		rest    string
	}{
		{"studio:~", true, "o-studio", "~"},
		{"studio:~/plan.md", true, "o-studio", "~/plan.md"},
		{"studio:~alice/plan.md", false, "", ""},
		{"home:~root/.bashrc", false, "", ""},
		{"studio:~foo", false, "", ""},
	}
	for _, tc := range cases {
		got, ok, err := ReadPath(tc.text, machines)
		if err != nil {
			t.Fatalf("%q: unexpected error %v", tc.text, err)
		}
		if ok != tc.wantOK {
			t.Fatalf("%q: ok = %t, want %t (got %+v)", tc.text, ok, tc.wantOK, got)
		}
		if ok && (got.Machine.ID != tc.machine || got.Rest != tc.rest) {
			t.Fatalf("%q: got (%s, %q), want (%s, %q)", tc.text, got.Machine.ID, got.Rest, tc.machine, tc.rest)
		}
	}
}
