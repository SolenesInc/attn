package surface

import (
	"path/filepath"
	"strings"
	"testing"
)

func TestParseInput(t *testing.T) {
	cases := []struct {
		name      string
		input     string
		wantTitle string
		wantCount int
		wantErr   bool
	}{
		{
			name:      "single json object with nodes",
			input:     `{"title": "Deploy", "nodes": [{"id": "t", "k": "text", "p": {"text": "Ready"}}]}`,
			wantTitle: "Deploy",
			wantCount: 1,
		},
		{
			name: "jsonl with nodes and ops",
			input: "{\"title\":\"Live\",\"nodes\":[{\"id\":\"a\",\"k\":\"text\",\"p\":{\"text\":\"One\"}}]}\n" +
				"{\"ops\":[[\"add\",\"b\",null,null,{\"id\":\"b\",\"k\":\"text\",\"p\":{\"text\":\"Two\"}}]]}\n",
			wantTitle: "Live",
			wantCount: 2,
		},
		{
			name:      "blank lines in jsonl",
			input:     "\n{\"nodes\":[{\"id\":\"a\",\"k\":\"text\",\"p\":{\"text\":\"One\"}}]}\n\n",
			wantCount: 1,
		},
		{
			name:    "empty input",
			input:   "   \n\t\n",
			wantErr: true,
		},
		{
			name:    "invalid json",
			input:   "{bad",
			wantErr: true,
		},
		{
			name:    "both nodes and ops in one frame",
			input:   `{"nodes":[{"id":"a","k":"text","p":{"text":"x"}}],"ops":[]}`,
			wantErr: true,
		},
		{
			name:    "neither nodes nor ops",
			input:   `{"title":"empty"}`,
			wantErr: true,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			frames, title, err := ParseInput([]byte(tc.input))
			if tc.wantErr {
				if err == nil {
					t.Fatalf("ParseInput(%q) = %+v, want error", tc.input, frames)
				}
				return
			}
			if err != nil {
				t.Fatalf("ParseInput(%q): %v", tc.input, err)
			}
			s := Load(nil)
			refused := ApplyFrames(s, frames)
			if len(refused) != 0 {
				t.Fatalf("unexpected refusals: %+v", refused)
			}
			if title != tc.wantTitle {
				t.Errorf("title = %q, want %q", title, tc.wantTitle)
			}
			if s.Count() != tc.wantCount {
				t.Errorf("Count() = %d, want %d", s.Count(), tc.wantCount)
			}
		})
	}
}

func TestPlainRendering(t *testing.T) {
	cases := []struct {
		name string
		doc  string
		want []string
	}{
		{
			name: "form with single choice, labelled field, check, and submit",
			doc: `{"nodes":[{"id":"f","k":"form","p":{"submit":"Send"},"c":[
				{"id":"c1","k":"choice","p":{"label":"Target","options":["staging","prod"],"value":"staging","recommended":"staging"}},
				{"id":"t1","k":"field","p":{"label":"Tag","placeholder":"v2.0"}},
				{"id":"k1","k":"check","p":{"label":"Notify","checked":true}}
			]}]}`,
			want: []string{"Target", "1. (*) staging (recommended)", "2. ( ) prod", "Tag", "> v2.0", "[x] Notify", "(Send)"},
		},
		{
			name: "multiple choice and unlabelled field with value",
			doc: `{"nodes":[
				{"id":"c2","k":"choice","p":{"label":"Flags","options":["a","b"],"multiple":true,"value":"b"}},
				{"id":"t2","k":"field","p":{"value":"hello"}}
			]}`,
			want: []string{"Flags", "1. [ ] a", "2. [x] b", "> hello"},
		},
		{
			name: "steps one by one",
			doc: `{"nodes":[{"id":"st","k":"steps","c":[
				{"id":"i1","k":"col","p":{"head":"First"},"c":[{"id":"i1.t","k":"text","p":{"text":"Alpha"}}]},
				{"id":"i2","k":"col","p":{"head":"Second"},"c":[{"id":"i2.t","k":"text","p":{"text":"Beta"}}]}
			]}]}`,
			want: []string{"[1/2]", "First", "Alpha", "[2/2]", "Second", "Beta"},
		},
		{
			name: "facts table and media",
			doc: `{"nodes":[
				{"id":"fa","k":"facts","p":{"rows":[["Branch","main"],["SHA","abc123"]]}},
				{"id":"tb","k":"table","p":{"caption":"Files","head":["File","Status"],"rows":[["a.go","ok"]]}},
				{"id":"md","k":"media","p":{"src":"shots/ui.png","alt":"UI shot","caption":"After fix"}}
			]}`,
			want: []string{"Branch: main", "SHA: abc123", "Files", "File", "Status", "a.go", "[media: UI shot]", "After fix"},
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			frames, _, err := ParseInput([]byte(tc.doc))
			if err != nil {
				t.Fatalf("ParseInput: %v", err)
			}
			s := Load(nil)
			if refused := ApplyFrames(s, frames); len(refused) != 0 {
				t.Fatalf("refused: %+v", refused)
			}
			plain := Plain(s)
			for _, w := range tc.want {
				if !strings.Contains(plain, w) {
					t.Errorf("plain form missing %q:\n%s", w, plain)
				}
			}
		})
	}
}

func TestNewKindValidationRefusals(t *testing.T) {
	cases := []struct {
		name string
		doc  string
	}{
		{name: "choice empty options", doc: `{"nodes":[{"id":"c","k":"choice","p":{"options":[]}}]}`},
		{name: "choice missing options", doc: `{"nodes":[{"id":"c","k":"choice","p":{"label":"Pick"}}]}`},
		{name: "choice non-string option", doc: `{"nodes":[{"id":"c","k":"choice","p":{"options":[123]}}]}`},
		{name: "facts missing rows", doc: `{"nodes":[{"id":"f","k":"facts","p":{}}]}`},
		{name: "facts non-list row", doc: `{"nodes":[{"id":"f","k":"facts","p":{"rows":["bad"]}}]}`},
		{name: "table missing head", doc: `{"nodes":[{"id":"t","k":"table","p":{"rows":[["a"]]}}]}`},
		{name: "table missing rows", doc: `{"nodes":[{"id":"t","k":"table","p":{"head":["A"]}}]}`},
		{name: "media missing src", doc: `{"nodes":[{"id":"m","k":"media","p":{"alt":"x"}}]}`},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			frames, _, err := ParseInput([]byte(tc.doc))
			if err != nil {
				t.Fatalf("ParseInput: %v", err)
			}
			s := Load(nil)
			if refused := ApplyFrames(s, frames); len(refused) == 0 {
				t.Fatalf("expected validation refusal for %s, got none", tc.name)
			}
		})
	}
}

func TestResolveMedia(t *testing.T) {
	frames, _, err := ParseInput([]byte(`{"nodes":[{"id":"m","k":"media","p":{"src":"shots/ui.png","alt":"UI"}}]}`))
	if err != nil {
		t.Fatalf("ParseInput: %v", err)
	}
	s := Load(nil)
	if refused := ApplyFrames(s, frames); len(refused) != 0 {
		t.Fatalf("refused: %+v", refused)
	}
	dir := filepath.Join("/tmp", "work")
	s.ResolveMedia(dir)
	snap := s.Snapshot()
	mediaNode := snap["m"].(map[string]any)["p"].(map[string]any)
	want := filepath.Join(dir, "shots/ui.png")
	if got := mediaNode["src"]; got != want {
		t.Errorf("resolved media src = %v, want %s", got, want)
	}
}
