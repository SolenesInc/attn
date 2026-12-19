package attndoc

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"slices"
	"unicode/utf8"
)

type FallbackReason string

const (
	FallbackNone               FallbackReason = ""
	FallbackConflictMarkers    FallbackReason = "conflict_markers"
	FallbackInvalidJSON        FallbackReason = "invalid_json"
	FallbackUnsupportedVersion FallbackReason = "unsupported_version"
)

type IDRepair struct {
	Old string
	New string
}

type ParseResult struct {
	Doc         Doc
	RawFallback bool
	Reason      FallbackReason
	Detail      string
	RepairedIDs []IDRepair
}

func ParseStrict(raw []byte) (Doc, error) {
	res := ParseTolerant(raw)
	if res.RawFallback {
		return Doc{}, fmt.Errorf("attndoc: %s: %s", res.Reason, res.Detail)
	}
	if len(res.RepairedIDs) > 0 {
		first := res.RepairedIDs[0]
		if first.Old == "" {
			return Doc{}, errors.New("attndoc: block has empty id")
		}
		return Doc{}, fmt.Errorf("attndoc: duplicate block id %q", first.Old)
	}
	return res.Doc, nil
}

func ParseTolerant(raw []byte) ParseResult {
	if hasConflictMarkers(raw) {
		return ParseResult{
			RawFallback: true,
			Reason:      FallbackConflictMarkers,
			Detail:      "file contains git merge conflict markers",
		}
	}
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 || trimmed[0] != '{' {
		return ParseResult{
			RawFallback: true,
			Reason:      FallbackInvalidJSON,
			Detail:      "expected a JSON object",
		}
	}

	var top map[string]json.RawMessage
	if err := decodeSingleValue(trimmed, &top); err != nil {
		return ParseResult{
			RawFallback: true,
			Reason:      FallbackInvalidJSON,
			Detail:      err.Error(),
		}
	}

	vRaw, hasV := top["v"]
	if !hasV {
		return ParseResult{
			RawFallback: true,
			Reason:      FallbackUnsupportedVersion,
			Detail:      "missing schema version field \"v\"",
		}
	}
	if isJSONNull(vRaw) {
		return ParseResult{
			RawFallback: true,
			Reason:      FallbackInvalidJSON,
			Detail:      "schema version \"v\" must be an integer",
		}
	}
	var version int
	if err := json.Unmarshal(vRaw, &version); err != nil {
		return ParseResult{
			RawFallback: true,
			Reason:      FallbackInvalidJSON,
			Detail:      fmt.Sprintf("invalid schema version: %v", err),
		}
	}
	if version != SchemaVersion {
		return ParseResult{
			RawFallback: true,
			Reason:      FallbackUnsupportedVersion,
			Detail:      fmt.Sprintf("unsupported schema version %d (want %d)", version, SchemaVersion),
		}
	}

	blocksRaw, hasBlocks := top["blocks"]
	if !hasBlocks || isJSONNull(blocksRaw) {
		return ParseResult{
			RawFallback: true,
			Reason:      FallbackInvalidJSON,
			Detail:      "missing \"blocks\" array",
		}
	}
	var rawBlocks []json.RawMessage
	if err := json.Unmarshal(blocksRaw, &rawBlocks); err != nil {
		return ParseResult{
			RawFallback: true,
			Reason:      FallbackInvalidJSON,
			Detail:      fmt.Sprintf("invalid \"blocks\" array: %v", err),
		}
	}

	doc := Doc{
		V:      version,
		Blocks: make([]Block, 0, len(rawBlocks)),
	}
	if pageRaw, ok := top["page"]; ok && !isJSONNull(pageRaw) {
		page, err := decodePage(pageRaw)
		if err != nil {
			return ParseResult{
				RawFallback: true,
				Reason:      FallbackInvalidJSON,
				Detail:      fmt.Sprintf("invalid \"page\": %v", err),
			}
		}
		if !page.isEmpty() {
			doc.Page = page
		}
	}
	for k, v := range top {
		if k == "v" || k == "page" || k == "blocks" {
			continue
		}
		if doc.Extra == nil {
			doc.Extra = map[string]json.RawMessage{}
		}
		doc.Extra[k] = cloneRaw(v)
	}

	for i, rb := range rawBlocks {
		blk, err := decodeBlock(rb)
		if err != nil {
			return ParseResult{
				RawFallback: true,
				Reason:      FallbackInvalidJSON,
				Detail:      fmt.Sprintf("block %d: %v", i, err),
			}
		}
		doc.Blocks = append(doc.Blocks, blk)
	}

	seen := map[string]bool{}
	var repairs []IDRepair
	repairBlockIDs(doc.Blocks, seen, &repairs)
	return ParseResult{
		Doc:         doc,
		RepairedIDs: repairs,
	}
}

func hasConflictMarkers(raw []byte) bool {
	hasOpen := false
	hasClose := false
	hasSep := false
	for line := range bytes.SplitSeq(raw, []byte{'\n'}) {
		trimmed := bytes.TrimSuffix(line, []byte{'\r'})
		switch {
		case bytes.Equal(trimmed, []byte("<<<<<<<")) || bytes.HasPrefix(trimmed, []byte("<<<<<<< ")):
			hasOpen = true
		case bytes.Equal(trimmed, []byte("=======")):
			hasSep = true
		case bytes.Equal(trimmed, []byte(">>>>>>>")) || bytes.HasPrefix(trimmed, []byte(">>>>>>> ")):
			hasClose = true
		}
	}
	return hasOpen && (hasSep || hasClose)
}

func decodeSingleValue(raw []byte, dst any) error {
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	if err := dec.Decode(dst); err != nil {
		return err
	}
	var trailing any
	if err := dec.Decode(&trailing); err != io.EOF {
		return errors.New("unexpected trailing tokens after JSON object")
	}
	return nil
}

func isJSONNull(raw json.RawMessage) bool {
	return bytes.Equal(bytes.TrimSpace(raw), []byte("null"))
}

func cloneRaw(raw json.RawMessage) json.RawMessage {
	cp := make(json.RawMessage, len(raw))
	copy(cp, raw)
	return cp
}

func decodePage(raw json.RawMessage) (*Page, error) {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(raw, &fields); err != nil {
		return nil, err
	}
	page := &Page{}
	for k, v := range fields {
		if k == "width" && !isJSONNull(v) {
			var width string
			if err := json.Unmarshal(v, &width); err != nil {
				return nil, fmt.Errorf("width: %w", err)
			}
			if width != "" {
				page.Width = width
				continue
			}
		}
		if page.Extra == nil {
			page.Extra = map[string]json.RawMessage{}
		}
		page.Extra[k] = cloneRaw(v)
	}
	return page, nil
}

func decodeBlock(raw json.RawMessage) (Block, error) {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(raw, &fields); err != nil {
		return Block{}, err
	}
	if fields == nil {
		return Block{}, errors.New("block must be a JSON object")
	}

	var blk Block
	if idRaw, ok := fields["id"]; ok && !isJSONNull(idRaw) {
		if err := json.Unmarshal(idRaw, &blk.ID); err != nil {
			return Block{}, fmt.Errorf("id: %w", err)
		}
	}
	tRaw, ok := fields["t"]
	if !ok {
		return Block{}, errors.New("missing block type \"t\"")
	}
	if err := json.Unmarshal(tRaw, &blk.T); err != nil || blk.T == "" {
		return Block{}, errors.New("block type \"t\" must be a non-empty string")
	}

	if attrsRaw, ok := fields["attrs"]; ok && !isJSONNull(attrsRaw) {
		var attrs map[string]json.RawMessage
		if err := json.Unmarshal(attrsRaw, &attrs); err != nil {
			return Block{}, fmt.Errorf("attrs: %w", err)
		}
		if len(attrs) > 0 {
			blk.Attrs = make(map[string]json.RawMessage, len(attrs))
			for k, v := range attrs {
				blk.Attrs[k] = cloneRaw(v)
			}
		}
	}

	if cRaw, ok := fields["c"]; ok && !isJSONNull(cRaw) {
		runs, err := decodeRuns(cRaw)
		if err != nil {
			return Block{}, fmt.Errorf("c: %w", err)
		}
		if len(runs) > 0 {
			blk.C = runs
		}
	}

	if kidsRaw, ok := fields["kids"]; ok && !isJSONNull(kidsRaw) {
		var rawKids []json.RawMessage
		if err := json.Unmarshal(kidsRaw, &rawKids); err != nil {
			return Block{}, fmt.Errorf("kids: %w", err)
		}
		if len(rawKids) > 0 {
			blk.Kids = make([]Block, 0, len(rawKids))
			for i, rk := range rawKids {
				kid, err := decodeBlock(rk)
				if err != nil {
					return Block{}, fmt.Errorf("kids[%d]: %w", i, err)
				}
				blk.Kids = append(blk.Kids, kid)
			}
		}
	}

	for k, v := range fields {
		switch k {
		case "id", "t", "attrs", "c", "kids":
			continue
		}
		if blk.Extra == nil {
			blk.Extra = map[string]json.RawMessage{}
		}
		blk.Extra[k] = cloneRaw(v)
	}
	return blk, nil
}

func decodeRuns(raw json.RawMessage) ([]Run, error) {
	var rawItems []json.RawMessage
	if err := json.Unmarshal(raw, &rawItems); err != nil {
		return nil, err
	}
	runs := make([]Run, 0, len(rawItems))
	for i, item := range rawItems {
		trimmed := bytes.TrimSpace(item)
		if len(trimmed) == 0 {
			return nil, fmt.Errorf("run %d is empty", i)
		}
		switch trimmed[0] {
		case '"':
			var text string
			if err := json.Unmarshal(trimmed, &text); err != nil {
				return nil, fmt.Errorf("run %d string: %w", i, err)
			}
			runs = append(runs, Run{Text: text})
		case '[':
			var pair []json.RawMessage
			if err := json.Unmarshal(trimmed, &pair); err != nil || len(pair) != 2 {
				return nil, fmt.Errorf("run %d tuple must be [text, marks]", i)
			}
			if isJSONNull(pair[0]) {
				return nil, fmt.Errorf("run %d text must be a string", i)
			}
			var text string
			if err := json.Unmarshal(pair[0], &text); err != nil {
				return nil, fmt.Errorf("run %d text: %w", i, err)
			}
			marks, err := decodeMarks(pair[1])
			if err != nil {
				return nil, fmt.Errorf("run %d marks: %w", i, err)
			}
			runs = append(runs, Run{Text: text, Marks: marks})
		default:
			return nil, fmt.Errorf("run %d must be string or [text, marks]", i)
		}
	}
	return runs, nil
}

func decodeMarks(raw json.RawMessage) ([]Mark, error) {
	if isJSONNull(raw) {
		return nil, errors.New("marks must be an array")
	}
	var rawMarks []json.RawMessage
	if err := json.Unmarshal(raw, &rawMarks); err != nil {
		return nil, err
	}
	marks := make([]Mark, 0, len(rawMarks))
	for i, rm := range rawMarks {
		var elems []json.RawMessage
		if err := json.Unmarshal(rm, &elems); err != nil || len(elems) == 0 {
			return nil, fmt.Errorf("mark %d must be non-empty array", i)
		}
		var tag string
		if err := json.Unmarshal(elems[0], &tag); err != nil || tag == "" {
			return nil, fmt.Errorf("mark %d tag must be non-empty string", i)
		}
		var args []json.RawMessage
		if len(elems) > 1 {
			args = make([]json.RawMessage, len(elems)-1)
			for j := 1; j < len(elems); j++ {
				args[j-1] = cloneRaw(elems[j])
			}
		}
		marks = append(marks, Mark{Tag: tag, Args: args})
	}
	return marks, nil
}

func repairBlockIDs(blocks []Block, seen map[string]bool, repairs *[]IDRepair) {
	for i := range blocks {
		id := blocks[i].ID
		if id == "" || seen[id] {
			var next string
			if id == "" {
				for n := 1; ; n++ {
					cand := fmt.Sprintf("b_missing_%d", n)
					if !seen[cand] {
						next = cand
						break
					}
				}
			} else {
				for n := 2; ; n++ {
					cand := fmt.Sprintf("%s_dup%d", id, n)
					if !seen[cand] {
						next = cand
						break
					}
				}
			}
			*repairs = append(*repairs, IDRepair{Old: id, New: next})
			blocks[i].ID = next
			id = next
		}
		seen[id] = true
		if len(blocks[i].Kids) > 0 {
			repairBlockIDs(blocks[i].Kids, seen, repairs)
		}
	}
}

// MarshalCanonical writes Shape A1 JSON with sorted object keys, no HTML escaping,
// and every Block object at every nesting depth on its own 2-space-indented line.
func MarshalCanonical(doc Doc) ([]byte, error) {
	if doc.V == 0 {
		doc.V = SchemaVersion
	}
	if doc.V != SchemaVersion {
		return nil, fmt.Errorf("attndoc: unsupported schema version %d", doc.V)
	}
	var buf bytes.Buffer
	buf.WriteString(`{"v":`)
	fmt.Fprintf(&buf, "%d", doc.V)

	if !doc.Page.isEmpty() {
		buf.WriteString(`,"page":`)
		if err := writeCanonicalPage(&buf, doc.Page); err != nil {
			return nil, err
		}
	}

	for _, k := range slices.Sorted(maps.Keys(doc.Extra)) {
		buf.WriteByte(',')
		writeJSONString(&buf, k)
		buf.WriteByte(':')
		if err := writeCanonicalRaw(&buf, doc.Extra[k]); err != nil {
			return nil, fmt.Errorf("attndoc: top-level %q: %w", k, err)
		}
	}

	if len(doc.Blocks) == 0 {
		buf.WriteString(`,"blocks":[]}`)
		buf.WriteByte('\n')
		return buf.Bytes(), nil
	}

	buf.WriteString(`,"blocks":[`)
	buf.WriteByte('\n')
	for i, blk := range doc.Blocks {
		if err := writeCanonicalBlock(&buf, blk, 1); err != nil {
			return nil, err
		}
		if i+1 < len(doc.Blocks) {
			buf.WriteByte(',')
		}
		buf.WriteByte('\n')
	}
	buf.WriteString("]}\n")
	return buf.Bytes(), nil
}

func writeCanonicalPage(buf *bytes.Buffer, page *Page) error {
	keys := make([]string, 0, len(page.Extra)+1)
	if page.Width != "" {
		keys = append(keys, "width")
	}
	for k := range page.Extra {
		if k == "width" && page.Width != "" {
			continue
		}
		keys = append(keys, k)
	}
	slices.Sort(keys)
	buf.WriteByte('{')
	for i, k := range keys {
		if i > 0 {
			buf.WriteByte(',')
		}
		writeJSONString(buf, k)
		buf.WriteByte(':')
		if k == "width" && page.Width != "" {
			writeJSONString(buf, page.Width)
		} else if err := writeCanonicalRaw(buf, page.Extra[k]); err != nil {
			return fmt.Errorf("page.%s: %w", k, err)
		}
	}
	buf.WriteByte('}')
	return nil
}

func writeCanonicalBlock(buf *bytes.Buffer, blk Block, depth int) error {
	if blk.ID == "" {
		return errors.New("attndoc: block id is required")
	}
	if blk.T == "" {
		return fmt.Errorf("attndoc: block %q type is required", blk.ID)
	}
	writeIndent(buf, depth)
	buf.WriteString(`{"id":`)
	writeJSONString(buf, blk.ID)
	buf.WriteString(`,"t":`)
	writeJSONString(buf, blk.T)

	if len(blk.Attrs) > 0 {
		buf.WriteString(`,"attrs":{`)
		for i, k := range slices.Sorted(maps.Keys(blk.Attrs)) {
			if i > 0 {
				buf.WriteByte(',')
			}
			writeJSONString(buf, k)
			buf.WriteByte(':')
			if err := writeCanonicalRaw(buf, blk.Attrs[k]); err != nil {
				return fmt.Errorf("block %q attr %q: %w", blk.ID, k, err)
			}
		}
		buf.WriteByte('}')
	}

	if len(blk.C) > 0 {
		buf.WriteString(`,"c":[`)
		for i, r := range blk.C {
			if i > 0 {
				buf.WriteByte(',')
			}
			if err := writeCanonicalRun(buf, r); err != nil {
				return fmt.Errorf("block %q run %d: %w", blk.ID, i, err)
			}
		}
		buf.WriteByte(']')
	}

	for _, k := range slices.Sorted(maps.Keys(blk.Extra)) {
		buf.WriteByte(',')
		writeJSONString(buf, k)
		buf.WriteByte(':')
		if err := writeCanonicalRaw(buf, blk.Extra[k]); err != nil {
			return fmt.Errorf("block %q extra %q: %w", blk.ID, k, err)
		}
	}

	if len(blk.Kids) > 0 {
		buf.WriteString(`,"kids":[`)
		buf.WriteByte('\n')
		for i, kid := range blk.Kids {
			if err := writeCanonicalBlock(buf, kid, depth+1); err != nil {
				return err
			}
			if i+1 < len(blk.Kids) {
				buf.WriteByte(',')
			}
			buf.WriteByte('\n')
		}
		writeIndent(buf, depth)
		buf.WriteString(`]}`)
		return nil
	}

	buf.WriteByte('}')
	return nil
}

func writeCanonicalRun(buf *bytes.Buffer, r Run) error {
	if len(r.Marks) == 0 {
		writeJSONString(buf, r.Text)
		return nil
	}
	buf.WriteByte('[')
	writeJSONString(buf, r.Text)
	buf.WriteString(",[")
	for i, m := range r.Marks {
		if i > 0 {
			buf.WriteByte(',')
		}
		if err := writeCanonicalMark(buf, m); err != nil {
			return err
		}
	}
	buf.WriteString("]]")
	return nil
}

func writeCanonicalMark(buf *bytes.Buffer, m Mark) error {
	buf.WriteByte('[')
	writeJSONString(buf, m.Tag)
	for _, arg := range m.Args {
		buf.WriteByte(',')
		if err := writeCanonicalRaw(buf, arg); err != nil {
			return err
		}
	}
	buf.WriteByte(']')
	return nil
}

func writeCanonicalRaw(buf *bytes.Buffer, raw json.RawMessage) error {
	var val any
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	if err := dec.Decode(&val); err != nil {
		return err
	}
	return writeCanonicalValue(buf, val)
}

func writeCanonicalValue(buf *bytes.Buffer, val any) error {
	switch v := val.(type) {
	case nil:
		buf.WriteString("null")
	case bool:
		if v {
			buf.WriteString("true")
		} else {
			buf.WriteString("false")
		}
	case json.Number:
		buf.WriteString(v.String())
	case string:
		writeJSONString(buf, v)
	case []any:
		buf.WriteByte('[')
		for i, elem := range v {
			if i > 0 {
				buf.WriteByte(',')
			}
			if err := writeCanonicalValue(buf, elem); err != nil {
				return err
			}
		}
		buf.WriteByte(']')
	case map[string]any:
		buf.WriteByte('{')
		for i, k := range slices.Sorted(maps.Keys(v)) {
			if i > 0 {
				buf.WriteByte(',')
			}
			writeJSONString(buf, k)
			buf.WriteByte(':')
			if err := writeCanonicalValue(buf, v[k]); err != nil {
				return err
			}
		}
		buf.WriteByte('}')
	default:
		return fmt.Errorf("unsupported JSON value %T", val)
	}
	return nil
}

func writeJSONString(buf *bytes.Buffer, s string) {
	buf.WriteByte('"')
	for i := 0; i < len(s); {
		b := s[i]
		if b < utf8.RuneSelf {
			switch b {
			case '"':
				buf.WriteString(`\"`)
			case '\\':
				buf.WriteString(`\\`)
			case '\b':
				buf.WriteString(`\b`)
			case '\f':
				buf.WriteString(`\f`)
			case '\n':
				buf.WriteString(`\n`)
			case '\r':
				buf.WriteString(`\r`)
			case '\t':
				buf.WriteString(`\t`)
			default:
				if b < 0x20 {
					fmt.Fprintf(buf, `\u%04x`, b)
				} else {
					buf.WriteByte(b)
				}
			}
			i++
			continue
		}
		r, size := utf8.DecodeRuneInString(s[i:])
		if r == utf8.RuneError && size == 1 {
			buf.WriteString(`\ufffd`)
		} else {
			buf.WriteString(s[i : i+size])
		}
		i += size
	}
	buf.WriteByte('"')
}

func writeIndent(buf *bytes.Buffer, depth int) {
	for range depth {
		buf.WriteString("  ")
	}
}

func (d Doc) MarshalJSON() ([]byte, error) {
	raw, err := MarshalCanonical(d)
	if err != nil {
		return nil, err
	}
	return bytes.TrimSuffix(raw, []byte{'\n'}), nil
}

func (d *Doc) UnmarshalJSON(raw []byte) error {
	parsed, err := ParseStrict(raw)
	if err != nil {
		return err
	}
	*d = parsed
	return nil
}

func (b Block) MarshalJSON() ([]byte, error) {
	var buf bytes.Buffer
	if err := writeCanonicalBlock(&buf, b, 0); err != nil {
		return nil, err
	}
	return buf.Bytes(), nil
}

func (b *Block) UnmarshalJSON(raw []byte) error {
	decoded, err := decodeBlock(raw)
	if err != nil {
		return err
	}
	*b = decoded
	return nil
}

func (m Mark) MarshalJSON() ([]byte, error) {
	var buf bytes.Buffer
	if err := writeCanonicalMark(&buf, m); err != nil {
		return nil, err
	}
	return buf.Bytes(), nil
}

func (m *Mark) UnmarshalJSON(raw []byte) error {
	marks, err := decodeMarks(json.RawMessage("[" + string(raw) + "]"))
	if err != nil || len(marks) != 1 {
		if err != nil {
			return err
		}
		return errors.New("invalid mark")
	}
	*m = marks[0]
	return nil
}
