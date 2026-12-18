package attndoc_test

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/attndoc"
)

func readGolden(t *testing.T, name string) []byte {
	t.Helper()
	data, err := os.ReadFile(filepath.Join("testdata", "golden", name))
	if err != nil {
		t.Fatalf("read golden %s: %v", name, err)
	}
	return data
}

func TestGoldenCanonicalRoundTripAndExport(t *testing.T) {
	fullRaw := readGolden(t, "full.attndoc")
	doc, err := attndoc.ParseStrict(fullRaw)
	if err != nil {
		t.Fatalf("ParseStrict(full.attndoc): %v", err)
	}
	got, err := attndoc.MarshalCanonical(doc)
	if err != nil {
		t.Fatalf("MarshalCanonical(full): %v", err)
	}
	if !bytes.Equal(got, fullRaw) {
		t.Fatalf("canonical round-trip mismatch:\ngot:\n%s\nwant:\n%s", got, fullRaw)
	}

	lines := strings.Split(strings.TrimSuffix(string(got), "\n"), "\n")
	blockLines := 0
	for _, line := range lines[1 : len(lines)-1] {
		trimmed := strings.TrimSpace(line)
		if strings.HasPrefix(trimmed, `{"id":`) {
			blockLines++
			if strings.Count(trimmed, `{"id":`) != 1 {
				t.Errorf("multiple blocks on one line: %s", line)
			}
		}
	}
	if blockLines < 20 {
		t.Fatalf("expected >=20 individual block lines in full.attndoc, got %d", blockLines)
	}

	wantMD := string(readGolden(t, "full.expected.md"))
	gotMD := attndoc.ExportMarkdown(doc)
	if strings.Contains(gotMD, "<!--") {
		t.Fatalf("ExportMarkdown emitted an HTML comment:\n%s", gotMD)
	}
	if gotMD != wantMD {
		t.Fatalf("ExportMarkdown mismatch:\ngot:\n%s\nwant:\n%s", gotMD, wantMD)
	}
	reimported := attndoc.ImportMarkdown(wantMD)
	if !strings.Contains(attndoc.PlainText(reimported), "redials | fast.") || strings.Contains(attndoc.PlainText(reimported), `\|`) {
		t.Fatalf("ImportMarkdown(full.expected.md) kept escaped pipe in PlainText: %q", attndoc.PlainText(reimported))
	}
	reexported := attndoc.ExportMarkdown(reimported)
	if strings.Contains(reexported, `\\|`) {
		t.Fatalf("ExportMarkdown(ImportMarkdown(full.expected.md)) doubled backslashes:\n%s", reexported)
	}

	if title := attndoc.Title(doc); title != "Relay reconnect design" {
		t.Fatalf("Title(full) = %q, want %q", title, "Relay reconnect design")
	}
	if plain := attndoc.PlainText(doc); !strings.Contains(plain, "Pings every 20 s") {
		t.Fatalf("PlainText(full) missing td cell content: %q", plain)
	}
	if links := attndoc.DocLinks(doc); len(links) != 1 || links[0] != "knowledge/relay.attndoc" {
		t.Fatalf("DocLinks(full) = %v, want [knowledge/relay.attndoc]", links)
	}
}

func TestGoldenUnknownsPreservedVerbatim(t *testing.T) {
	raw := readGolden(t, "unknowns.attndoc")
	doc, err := attndoc.ParseStrict(raw)
	if err != nil {
		t.Fatalf("ParseStrict(unknowns.attndoc): %v", err)
	}
	got, err := attndoc.MarshalCanonical(doc)
	if err != nil {
		t.Fatalf("MarshalCanonical(unknowns): %v", err)
	}
	if !bytes.Equal(got, raw) {
		t.Fatalf("unknowns round-trip lost data:\ngot:\n%s\nwant:\n%s", got, raw)
	}
}

func TestGoldenTolerantParseAndDuplicateIDRepair(t *testing.T) {
	dupRaw := readGolden(t, "duplicate_ids.attndoc")
	if _, err := attndoc.ParseStrict(dupRaw); err == nil {
		t.Fatal("ParseStrict(duplicate_ids.attndoc) succeeded, want duplicate-id error")
	}
	res := attndoc.ParseTolerant(dupRaw)
	if res.RawFallback {
		t.Fatalf("ParseTolerant(duplicate_ids.attndoc) fell back to raw: %s (%s)", res.Reason, res.Detail)
	}
	if len(res.RepairedIDs) != 4 {
		t.Fatalf("expected 4 repaired IDs, got %+v", res.RepairedIDs)
	}
	got, err := attndoc.MarshalCanonical(res.Doc)
	if err != nil {
		t.Fatalf("MarshalCanonical(repaired): %v", err)
	}
	want := readGolden(t, "duplicate_ids.repaired.attndoc")
	if !bytes.Equal(got, want) {
		t.Fatalf("repaired output mismatch:\ngot:\n%s\nwant:\n%s", got, want)
	}

	for _, tc := range []struct {
		file   string
		reason attndoc.FallbackReason
	}{
		{"malformed_json.attndoc", attndoc.FallbackInvalidJSON},
		{"conflict_markers.attndoc", attndoc.FallbackConflictMarkers},
		{"unsupported_version.attndoc", attndoc.FallbackUnsupportedVersion},
	} {
		r := attndoc.ParseTolerant(readGolden(t, tc.file))
		if !r.RawFallback || r.Reason != tc.reason {
			t.Errorf("ParseTolerant(%s) = {RawFallback:%v, Reason:%q}, want {true, %q}", tc.file, r.RawFallback, r.Reason, tc.reason)
		}
	}

	var parity struct {
		Invalid []struct {
			Name   string                 `json:"name"`
			Raw    string                 `json:"raw"`
			Reason attndoc.FallbackReason `json:"reason"`
		} `json:"invalid"`
		Canonical []struct {
			Name string `json:"name"`
			Raw  string `json:"raw"`
			Want string `json:"want"`
		} `json:"canonical"`
	}
	if err := json.Unmarshal(readGolden(t, "parity_cases.json"), &parity); err != nil {
		t.Fatalf("unmarshal parity_cases.json: %v", err)
	}
	for _, tc := range parity.Invalid {
		r := attndoc.ParseTolerant([]byte(tc.Raw))
		if !r.RawFallback || r.Reason != tc.Reason {
			t.Errorf("parity invalid %q: got {RawFallback:%v, Reason:%q}, want {true, %q}", tc.Name, r.RawFallback, r.Reason, tc.Reason)
		}
	}
	for _, tc := range parity.Canonical {
		doc, err := attndoc.ParseStrict([]byte(tc.Raw))
		if err != nil {
			t.Fatalf("parity canonical %q ParseStrict: %v", tc.Name, err)
		}
		got, err := attndoc.MarshalCanonical(doc)
		if err != nil {
			t.Fatalf("parity canonical %q MarshalCanonical: %v", tc.Name, err)
		}
		if string(got) != tc.Want {
			t.Errorf("parity canonical %q:\ngot:  %q\nwant: %q", tc.Name, string(got), tc.Want)
		}
	}
}

func TestImportAndExportGFMRoundTrip(t *testing.T) {
	md := strings.Join([]string{
		"# Title",
		"",
		"Intro with **bold**, *italic*, ~~strike~~, `code`, and [link](https://example.com).",
		"",
		"| Name | Count | Notes |",
		"| --- | :---: | ---: |",
		"| **A** | 1 | Line 1<br>`Line 2` |",
		"",
		"> [!WARNING]",
		"> Watch the queue.",
		"",
		"- [x] Done",
		"- [ ] Pending",
		"",
		"```mermaid",
		"graph TD",
		"  A-->B",
		"```",
		"",
		"<div class=\"custom\">keep raw</div>",
		"",
	}, "\n")

	doc1 := attndoc.ImportMarkdown(md)
	doc2 := attndoc.ImportMarkdown(md)
	raw1, err := attndoc.MarshalCanonical(doc1)
	if err != nil {
		t.Fatalf("MarshalCanonical(doc1): %v", err)
	}
	raw2, err := attndoc.MarshalCanonical(doc2)
	if err != nil {
		t.Fatalf("MarshalCanonical(doc2): %v", err)
	}
	if !bytes.Equal(raw1, raw2) {
		t.Fatalf("ImportMarkdown IDs are not deterministic:\n%s\nvs\n%s", raw1, raw2)
	}
	if _, err := attndoc.ParseStrict(raw1); err != nil {
		t.Fatalf("imported canonical doc failed ParseStrict: %v", err)
	}

	exported := attndoc.ExportMarkdown(doc1)
	if strings.Contains(exported, "<!--") {
		t.Fatalf("exported markdown contains HTML comment:\n%s", exported)
	}
	if exported != md {
		t.Fatalf("GFM round-trip mismatch:\ngot:\n%s\nwant:\n%s", exported, md)
	}

	edgeMD := strings.Join([]string{
		"# Heading<br>Subline",
		"",
		`Escapes: \*not italic\*, \\|, \&amp;, &amp;, &mdash;, &#x1F680;, &#0;.`,
		"",
		"First line\\",
		"Second line",
		"",
		"1. First",
		"   - Sub-item",
		"2. Second",
		"",
		"## Two-digit list",
		"",
		"10. Tenth\\",
		"    Continued",
		"    - Deep bullet",
		"",
		"- Context",
		"- [x] Done",
		"- [ ] Pending",
		"",
		"<pre>",
		"line 1",
		"line 2",
		"</pre>",
		"",
	}, "\n")
	edgeDoc := attndoc.ImportMarkdown(edgeMD)
	edgePlain := attndoc.PlainText(edgeDoc)
	wantEscaped := "Escapes: *not italic*, \\|, &amp;, &, —, 🚀, \uFFFD."
	if !strings.Contains(edgePlain, wantEscaped) {
		t.Fatalf("escaped/entity text not decoded cleanly:\nplain:\n%s\nwant substring:\n%s", edgePlain, wantEscaped)
	}
	if len(edgeDoc.Blocks) != 8 {
		t.Fatalf("unexpected block count %d in edgeDoc: %+v", len(edgeDoc.Blocks), edgeDoc.Blocks)
	}
	if edgeDoc.Blocks[3].T != attndoc.BlockOrdered || len(edgeDoc.Blocks[3].Kids) != 2 || len(edgeDoc.Blocks[3].Kids[0].Kids) != 1 {
		t.Fatalf("ordered list nesting lost: %+v", edgeDoc.Blocks[3])
	}
	mixed := edgeDoc.Blocks[6]
	if mixed.T != attndoc.BlockBullet || len(mixed.Kids) != 3 || mixed.Kids[0].T != attndoc.BlockListItem || mixed.Kids[1].T != attndoc.BlockTodo || mixed.Kids[2].T != attndoc.BlockTodo {
		t.Fatalf("mixed bullet/task list lost task items: %+v", mixed)
	}
	if done, _ := mixed.Kids[1].AttrBool("checked"); !done {
		t.Fatalf("mixed task item checked=false, want true")
	}
	if got := attndoc.RunsPlainText(mixed.Kids[1].C); got != "Done" {
		t.Fatalf("mixed task item text = %q, want %q", got, "Done")
	}
	htmlBlk := edgeDoc.Blocks[7]
	if htmlBlk.T != attndoc.BlockRawMD || attndoc.RunsPlainText(htmlBlk.C) != "<pre>\nline 1\nline 2\n</pre>" {
		t.Fatalf("multi-line HTML block corrupted: %+v", htmlBlk)
	}

	edgeExported := attndoc.ExportMarkdown(edgeDoc)
	edgeReimported := attndoc.ImportMarkdown(edgeExported)
	if edgeReimported.Blocks[3].T != attndoc.BlockOrdered || len(edgeReimported.Blocks[3].Kids) != 2 || len(edgeReimported.Blocks[3].Kids[0].Kids) != 1 {
		t.Fatalf("ordered list nesting flattened after ExportMarkdown:\n%s", edgeExported)
	}
	if edgeReimported.Blocks[5].T != attndoc.BlockOrdered || len(edgeReimported.Blocks[5].Kids) != 1 || len(edgeReimported.Blocks[5].Kids[0].Kids) != 1 {
		t.Fatalf("two-digit ordered list nesting flattened after ExportMarkdown:\n%s", edgeExported)
	}
	if start, _ := edgeReimported.Blocks[5].AttrInt("start"); start != 10 {
		t.Fatalf("two-digit ordered list start = %d, want 10:\n%s", start, edgeExported)
	}
	if got := attndoc.RunsPlainText(edgeReimported.Blocks[0].C); got != "Heading\nSubline" {
		t.Fatalf("heading line break lost on round-trip: %q\nmd:\n%s", got, edgeExported)
	}
	if got := attndoc.RunsPlainText(edgeReimported.Blocks[2].C); got != "First line\nSecond line" {
		t.Fatalf("paragraph hard break lost on round-trip: %q\nmd:\n%s", got, edgeExported)
	}
	if got := attndoc.RunsPlainText(edgeReimported.Blocks[5].Kids[0].C); got != "Tenth\nContinued" {
		t.Fatalf("ordered list item hard break lost on round-trip: %q\nmd:\n%s", got, edgeExported)
	}
	reMixed := edgeReimported.Blocks[6]
	if reMixed.T != attndoc.BlockBullet || len(reMixed.Kids) != 3 || reMixed.Kids[1].T != attndoc.BlockTodo || reMixed.Kids[2].T != attndoc.BlockTodo {
		t.Fatalf("mixed bullet/task list lost after round-trip:\n%s", edgeExported)
	}
}

func TestGoldenUTF8UTF16Offsets(t *testing.T) {
	var cases []struct {
		Name  string `json:"name"`
		Text  string `json:"text"`
		Pairs []struct {
			UTF8  int `json:"utf8"`
			UTF16 int `json:"utf16"`
		} `json:"pairs"`
	}
	if err := json.Unmarshal(readGolden(t, "offsets.json"), &cases); err != nil {
		t.Fatalf("unmarshal offsets.json: %v", err)
	}
	for _, tc := range cases {
		for _, pair := range tc.Pairs {
			got16, err := attndoc.UTF8ToUTF16Offset(tc.Text, pair.UTF8)
			if err != nil || got16 != pair.UTF16 {
				t.Errorf("%s UTF8ToUTF16Offset(%d) = (%d, %v), want (%d, nil)", tc.Name, pair.UTF8, got16, err, pair.UTF16)
			}
			got8, err := attndoc.UTF16ToUTF8Offset(tc.Text, pair.UTF16)
			if err != nil || got8 != pair.UTF8 {
				t.Errorf("%s UTF16ToUTF8Offset(%d) = (%d, %v), want (%d, nil)", tc.Name, pair.UTF16, got8, err, pair.UTF8)
			}
		}
	}
}
