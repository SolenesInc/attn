package surface

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"path/filepath"
	"strings"
)

// Frame is one parsed line or object describing a surface update: either a whole tree in Nodes,
// incremental Ops, or a Hello handshake.
type Frame struct {
	Hello   int               `json:"hello,omitempty"`
	App     string            `json:"app,omitempty"`
	Surface string            `json:"surface,omitempty"`
	Title   string            `json:"title,omitempty"`
	Nodes   json.RawMessage   `json:"nodes,omitempty"`
	Ops     []json.RawMessage `json:"ops,omitempty"`
}

// ParseInput parses a surface file or stream body into frames. It accepts either a single JSON
// object (pretty-printed or compact) or JSON Lines, reusing the exact wire shapes a module program
// writes.
func ParseInput(data []byte) ([]Frame, string, error) {
	trimmed := bytes.TrimSpace(data)
	if len(trimmed) == 0 {
		return nil, "", fmt.Errorf("the surface input is empty")
	}
	var single Frame
	if err := decodeFrame(trimmed, &single); err == nil && hasFrameField(single) {
		return []Frame{single}, single.Title, nil
	}
	var frames []Frame
	var title string
	scanner := bufio.NewScanner(bytes.NewReader(trimmed))
	scanner.Buffer(make([]byte, 0, 64*1024), 16<<20)
	lineNo := 0
	for scanner.Scan() {
		lineNo++
		line := bytes.TrimSpace(scanner.Bytes())
		if len(line) == 0 {
			continue
		}
		var frame Frame
		if err := decodeFrame(line, &frame); err != nil {
			return nil, "", fmt.Errorf("line %d: %w", lineNo, err)
		}
		if !hasFrameField(frame) {
			return nil, "", fmt.Errorf("line %d: expected nodes, ops or hello", lineNo)
		}
		if title == "" && frame.Title != "" {
			title = frame.Title
		}
		frames = append(frames, frame)
	}
	if err := scanner.Err(); err != nil {
		return nil, "", err
	}
	if len(frames) == 0 {
		return nil, "", fmt.Errorf("the surface input holds no frames")
	}
	return frames, title, nil
}

func decodeFrame(raw []byte, out *Frame) error {
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	if err := dec.Decode(out); err != nil {
		return err
	}
	if dec.More() {
		return fmt.Errorf("unexpected trailing data")
	}
	var extra json.RawMessage
	if err := dec.Decode(&extra); err == nil {
		return fmt.Errorf("unexpected trailing JSON")
	}
	if len(out.Nodes) > 0 && out.Ops != nil {
		return fmt.Errorf("a surface frame gives ops or nodes, not both")
	}
	return nil
}

func hasFrameField(f Frame) bool {
	return len(f.Nodes) > 0 || f.Ops != nil || f.Hello > 0
}

// ApplyFrames applies parsed frames to s in order, returning any refusals from the catalog check.
func ApplyFrames(s *Surface, frames []Frame) []Refusal {
	var refused []Refusal
	for _, f := range frames {
		switch {
		case len(f.Nodes) > 0 && f.Ops != nil:
			refused = append(refused, Refusal{Reason: "a frame gives ops or nodes, not both"})
		case len(f.Nodes) > 0:
			refused = append(refused, s.Replace(f.Nodes)...)
		case f.Ops != nil:
			refused = append(refused, s.Apply(f.Ops)...)
		}
	}
	return refused
}

// ResolveMedia rewrites relative src paths on media nodes against baseDir so the app finds them.
func (s *Surface) ResolveMedia(baseDir string) {
	if baseDir == "" {
		return
	}
	for id, node := range s.nodes {
		if node.Kind != "media" {
			continue
		}
		src, _ := node.Props["src"].(string)
		if src == "" || filepath.IsAbs(src) {
			continue
		}
		resolved := filepath.Clean(filepath.Join(baseDir, src))
		_ = s.set(id, map[string]any{"src": resolved})
	}
}

// Files are the files the surface shows: each media node's src, and each file a node drags out.
func (s *Surface) Files() []string {
	var paths []string
	for _, node := range s.nodes {
		if src, _ := node.Props["src"].(string); node.Kind == "media" && src != "" {
			paths = append(paths, src)
		}
		if path, _ := node.Props["file"].(string); path != "" {
			paths = append(paths, path)
		}
	}
	return paths
}

// Count returns the number of nodes in the surface.
func (s *Surface) Count() int {
	return len(s.nodes)
}

// Commit advances the surface's baseline to its current state so subsequent Changes calls report
// only deltas made after Commit.
func (s *Surface) Commit() {
	s.before = map[string]*Node{}
	s.order = nil
}

// Snapshot returns the stored representation of all current nodes, matching <data>/nodes.
func (s *Surface) Snapshot() map[string]any {
	out := make(map[string]any, len(s.nodes))
	for id, node := range s.nodes {
		out[id] = node.stored()
	}
	return out
}

// Plain renders the surface as plain text, following each kind's plain form in the catalog.
func Plain(s *Surface) string {
	if s == nil {
		return ""
	}
	var out []string
	for _, id := range s.Children(Root) {
		if block := plainNode(s, id); block != "" {
			out = append(out, block)
		}
	}
	if len(out) == 0 {
		return ""
	}
	return strings.Join(out, "\n") + "\n"
}

func plainNode(s *Surface, id string) string {
	node, ok := s.Node(id)
	if !ok {
		return ""
	}
	str := func(key string) string {
		v, _ := node.Props[key].(string)
		return v
	}
	flag := func(key string) bool {
		v, _ := node.Props[key].(bool)
		return v
	}
	switch node.Kind {
	case "row":
		var parts []string
		for _, child := range s.Children(id) {
			if text := plainNode(s, child); text != "" {
				parts = append(parts, strings.ReplaceAll(text, "\n", " "))
			}
		}
		return strings.Join(parts, "  ")
	case "col", "form":
		var lines []string
		if head := str("head"); head != "" {
			lines = append(lines, head)
		}
		for _, child := range s.Children(id) {
			if block := plainNode(s, child); block != "" {
				lines = append(lines, block)
			}
		}
		if submit := str("submit"); submit != "" {
			lines = append(lines, "("+submit+")")
		}
		return strings.Join(lines, "\n")
	case "card":
		var lines []string
		lines = append(lines, "---")
		for _, child := range s.Children(id) {
			if block := plainNode(s, child); block != "" {
				lines = append(lines, indent(block, "  "))
			}
		}
		return strings.Join(lines, "\n")
	case "text", "md":
		return str("text")
	case "badge":
		return "[" + str("text") + "]"
	case "date":
		return str("value")
	case "check":
		mark := "[ ]"
		if flag("checked") {
			mark = "[x]"
		}
		if label := str("label"); label != "" {
			return mark + " " + label
		}
		return mark
	case "field":
		val := str("value")
		if val == "" {
			val = str("placeholder")
		}
		line := "> " + val
		if label := str("label"); label != "" {
			return label + "\n" + line
		}
		return line
	case "button":
		return "(" + str("label") + ")"
	case "choice":
		var lines []string
		if label := str("label"); label != "" {
			lines = append(lines, label)
		}
		multi := flag("multiple")
		picked := str("value")
		rec := str("recommended")
		for i, opt := range stringList(node.Props["options"]) {
			mark := "( )"
			if multi {
				mark = "[ ]"
			}
			if opt == picked {
				if multi {
					mark = "[x]"
				} else {
					mark = "(*)"
				}
			}
			suffix := ""
			if rec != "" && opt == rec {
				suffix = " (recommended)"
			}
			lines = append(lines, fmt.Sprintf("%d. %s %s%s", i+1, mark, opt, suffix))
		}
		return strings.Join(lines, "\n")
	case "steps":
		kids := s.Children(id)
		var sections []string
		for i, child := range kids {
			header := fmt.Sprintf("[%d/%d]", i+1, len(kids))
			if block := plainNode(s, child); block != "" {
				sections = append(sections, header+"\n"+block)
			} else {
				sections = append(sections, header)
			}
		}
		return strings.Join(sections, "\n\n")
	case "facts":
		rows := stringRows(node.Props["rows"])
		var lines []string
		for _, row := range rows {
			switch len(row) {
			case 0:
			case 1:
				lines = append(lines, row[0])
			default:
				lines = append(lines, row[0]+": "+row[1])
			}
		}
		return strings.Join(lines, "\n")
	case "table":
		return plainTable(str("caption"), stringList(node.Props["head"]), stringRows(node.Props["rows"]))
	case "media":
		label := str("alt")
		if label == "" {
			label = str("src")
		}
		line := "[media: " + label + "]"
		if caption := str("caption"); caption != "" {
			return line + "\n" + caption
		}
		return line
	default:
		return ""
	}
}

func indent(text, prefix string) string {
	lines := strings.Split(text, "\n")
	for i, line := range lines {
		lines[i] = prefix + line
	}
	return strings.Join(lines, "\n")
}

func stringList(v any) []string {
	raw, _ := v.([]any)
	out := make([]string, 0, len(raw))
	for _, item := range raw {
		if s, ok := item.(string); ok {
			out = append(out, s)
		}
	}
	return out
}

func stringRows(v any) [][]string {
	raw, _ := v.([]any)
	out := make([][]string, 0, len(raw))
	for _, row := range raw {
		out = append(out, stringList(row))
	}
	return out
}

func plainTable(caption string, head []string, rows [][]string) string {
	cols := len(head)
	for _, row := range rows {
		if len(row) > cols {
			cols = len(row)
		}
	}
	widths := make([]int, cols)
	measure := func(cells []string) {
		for i, c := range cells {
			if len([]rune(c)) > widths[i] {
				widths[i] = len([]rune(c))
			}
		}
	}
	measure(head)
	for _, row := range rows {
		measure(row)
	}
	formatRow := func(cells []string) string {
		parts := make([]string, cols)
		for i := range cols {
			cell := ""
			if i < len(cells) {
				cell = cells[i]
			}
			pad := widths[i] - len([]rune(cell))
			if pad > 0 {
				cell += strings.Repeat(" ", pad)
			}
			parts[i] = cell
		}
		return strings.TrimRight(strings.Join(parts, "  "), " ")
	}
	var lines []string
	if caption != "" {
		lines = append(lines, caption)
	}
	if len(head) > 0 {
		lines = append(lines, formatRow(head))
		sep := make([]string, cols)
		for i, w := range widths {
			if w < 1 {
				w = 1
			}
			sep[i] = strings.Repeat("-", w)
		}
		lines = append(lines, strings.Join(sep, "  "))
	}
	for _, row := range rows {
		lines = append(lines, formatRow(row))
	}
	return strings.Join(lines, "\n")
}
