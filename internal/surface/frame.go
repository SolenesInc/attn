package surface

import (
	"bytes"
	"encoding/json"
	"fmt"
	"maps"
	"math"
	"reflect"
	"slices"
	"sort"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/surface/catalog"
)

// Root is the parent of a surface's top nodes.
const Root = ""

// MaxDepth is the deepest nesting a surface accepts. The Kanban board peaks at
// depth 6; attn-tile overflows an 8 MiB stack around depth 1,000 (2026-12-20).
const MaxDepth = 64

// A Node is one node as the home keeps it under <data>/nodes/<id>: its kind, props, parent and
// position among its siblings, which sort by position, then id.
type Node struct {
	Kind   string
	Props  map[string]any
	Parent string
	At     string
}

func (n Node) stored() map[string]any {
	out := map[string]any{"k": n.Kind, "parent": n.Parent, "at": n.At}
	if len(n.Props) > 0 {
		out["p"] = n.Props
	}
	return out
}

// A Refusal is one op the home did not apply, or one node of a whole surface it left out.
type Refusal struct {
	Op     *int   `json:"op,omitempty"`
	ID     string `json:"id,omitempty"`
	Reason string `json:"reason"`
}

// A Surface is one surface's nodes while a frame applies to them.
type Surface struct {
	nodes  map[string]*Node
	kids   map[string][]string
	before map[string]*Node
	order  []string
	strays map[string]*Node
}

// Load reads the nodes a surface keeps, the value at <data>/nodes. A kept node whose parents do
// not lead to the top, such as one under a missing node or in a loop of parents, is a stray: the
// surface does not hold it, and a whole surface sent again removes it.
func Load(stored any) *Surface {
	s := &Surface{nodes: map[string]*Node{}, kids: map[string][]string{}, before: map[string]*Node{}, strays: map[string]*Node{}}
	nodes, _ := stored.(map[string]any)
	byParent := map[string][]string{}
	for id, raw := range nodes {
		fields, _ := raw.(map[string]any)
		node := &Node{}
		node.Kind, _ = fields["k"].(string)
		node.Props, _ = fields["p"].(map[string]any)
		node.Parent, _ = fields["parent"].(string)
		node.At, _ = fields["at"].(string)
		s.strays[id] = node
		if goodID(id) == nil {
			byParent[node.Parent] = append(byParent[node.Parent], id)
		}
	}
	for reached := []string{Root}; len(reached) > 0; reached = reached[1:] {
		parent := reached[0]
		for _, id := range byParent[parent] {
			s.nodes[id] = s.strays[id]
			delete(s.strays, id)
			s.kids[parent] = append(s.kids[parent], id)
			reached = append(reached, id)
		}
	}
	for parent := range s.kids {
		s.sortKids(parent)
	}
	return s
}

func (s *Surface) sortKids(parent string) {
	kids := s.kids[parent]
	sort.Slice(kids, func(i, j int) bool { return s.less(kids[i], kids[j]) })
}

func (s *Surface) less(a, b string) bool {
	na, nb := s.nodes[a], s.nodes[b]
	if na.At != nb.At {
		return na.At < nb.At
	}
	return a < b
}

// Children is the ids under parent, in order.
func (s *Surface) Children(parent string) []string { return s.kids[parent] }

// Node is the node id, if the surface holds it.
func (s *Surface) Node(id string) (Node, bool) {
	node, ok := s.nodes[id]
	if !ok {
		return Node{}, false
	}
	return *node, true
}

func (s *Surface) touch(id string) {
	if _, seen := s.before[id]; seen {
		return
	}
	s.order = append(s.order, id)
	if node, ok := s.nodes[id]; ok {
		was := *node
		s.before[id] = &was
	} else {
		s.before[id] = nil
	}
}

func (s *Surface) unlink(id string) {
	parent := s.nodes[id].Parent
	kids := s.kids[parent]
	if i := slices.Index(kids, id); i >= 0 {
		s.kids[parent] = slices.Delete(kids, i, i+1)
	}
}

func (s *Surface) link(id string) {
	parent := s.nodes[id].Parent
	kids := s.kids[parent]
	i := sort.Search(len(kids), func(i int) bool { return s.less(id, kids[i]) })
	s.kids[parent] = slices.Insert(kids, i, id)
}

// Changes is what the frames applied so far change at the data name, as path changes under
// <data>/nodes: a new node whole, and of a node that stays only the fields that moved.
func (s *Surface) Changes(data string) []modules.Change {
	var changes []modules.Change
	at := func(id string, field ...string) []string {
		return append([]string{data, "nodes", id}, field...)
	}
	for _, id := range s.order {
		was, now := s.before[id], s.nodes[id]
		switch {
		case was == nil && now == nil:
		case now == nil:
			changes = append(changes, modules.Change{Path: at(id)})
		case was == nil || was.Kind != now.Kind:
			changes = append(changes, modules.Change{Path: at(id), Value: now.stored()})
		default:
			if !reflect.DeepEqual(was.Props, now.Props) {
				if len(now.Props) == 0 {
					changes = append(changes, modules.Change{Path: at(id, "p")})
				} else {
					changes = append(changes, modules.Change{Path: at(id, "p"), Value: now.Props})
				}
			}
			if was.Parent != now.Parent {
				changes = append(changes, modules.Change{Path: at(id, "parent"), Value: now.Parent})
			}
			if was.At != now.At {
				changes = append(changes, modules.Change{Path: at(id, "at"), Value: now.At})
			}
		}
	}
	return changes
}

// An In is a node as a program writes it: {"id", "k", "p", "c"}.
type In struct {
	ID       string         `json:"id"`
	Kind     string         `json:"k"`
	Props    map[string]any `json:"p"`
	Children []In           `json:"c"`
}

func decode(raw []byte, into any) error {
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	decoder.DisallowUnknownFields()
	return decoder.Decode(into)
}

// Apply applies each op of a frame in order. An op it refuses changes nothing, and the ops after
// it still apply.
func (s *Surface) Apply(ops []json.RawMessage) []Refusal {
	var refused []Refusal
	for i, raw := range ops {
		if err := s.op(raw); err != nil {
			index := i
			refused = append(refused, Refusal{Op: &index, Reason: err.Error()})
		}
	}
	return refused
}

func (s *Surface) op(raw json.RawMessage) error {
	var parts []json.RawMessage
	if err := json.Unmarshal(raw, &parts); err != nil || len(parts) == 0 {
		return fmt.Errorf("an op is a list that starts with add, set, text, move or del")
	}
	var name string
	if err := json.Unmarshal(parts[0], &name); err != nil {
		return fmt.Errorf("an op is a list that starts with add, set, text, move or del")
	}
	args := parts[1:]
	text := func(i int, what string) (string, error) {
		var v *string
		if i >= len(args) || json.Unmarshal(args[i], &v) != nil {
			return "", fmt.Errorf("%s: %s is not text", name, what)
		}
		if v == nil {
			return "", nil
		}
		return *v, nil
	}
	want := map[string]int{"add": 4, "set": 2, "text": 3, "move": 3, "del": 1}[name]
	if want == 0 {
		return fmt.Errorf("%q is not an op: one of add, set, text, move or del", name)
	}
	if len(args) != want {
		return fmt.Errorf("%s takes %d values after its name, not %d", name, want, len(args))
	}
	id, err := text(0, "the id")
	if err != nil {
		return err
	}
	switch name {
	case "add":
		parent, err := text(1, "the parent")
		if err != nil {
			return err
		}
		before, err := text(2, "before")
		if err != nil {
			return err
		}
		var node In
		if err := decode(args[3], &node); err != nil {
			return fmt.Errorf("add %s: the node is not {\"id\", \"k\", \"p\", \"c\"}: %v", id, err)
		}
		if node.ID == "" {
			node.ID = id
		}
		if node.ID != id {
			return fmt.Errorf("add %s: the node's id is %q", id, node.ID)
		}
		return s.add(node, parent, before)
	case "set":
		props := map[string]any{}
		if err := decode(args[1], &props); err != nil {
			return fmt.Errorf("set %s: the props are not an object: %v", id, err)
		}
		return s.set(id, props)
	case "text":
		mode, err := text(1, "the mode")
		if err != nil {
			return err
		}
		value, err := text(2, "the text")
		if err != nil {
			return err
		}
		return s.text(id, mode, value)
	case "move":
		parent, err := text(1, "the parent")
		if err != nil {
			return err
		}
		before, err := text(2, "before")
		if err != nil {
			return err
		}
		return s.move(id, parent, before)
	default:
		return s.del(id)
	}
}

func goodID(id string) error {
	switch {
	case id == "":
		return fmt.Errorf("a node's id is empty")
	case strings.Contains(id, "/"):
		return fmt.Errorf("node id %q holds /", id)
	}
	return nil
}

func (s *Surface) holder(parent string) error {
	if parent == Root {
		return nil
	}
	node, ok := s.nodes[parent]
	if !ok {
		return fmt.Errorf("no node %s", parent)
	}
	if kind, _ := catalog.Named(node.Kind); !kind.Children {
		return fmt.Errorf("%s is a %s, which holds no children", parent, node.Kind)
	}
	return nil
}

// place is the position of a node put under parent before the child before, or at the end.
func (s *Surface) place(parent, before string, skip string) (string, error) {
	kids := slices.DeleteFunc(slices.Clone(s.kids[parent]), func(id string) bool { return id == skip })
	if before == "" {
		if len(kids) == 0 {
			return Between("", "")
		}
		return Between(s.nodes[kids[len(kids)-1]].At, "")
	}
	i := slices.Index(kids, before)
	if i < 0 {
		return "", fmt.Errorf("%s is not a child of %s", before, nameOf(parent))
	}
	prev := ""
	if i > 0 {
		prev = s.nodes[kids[i-1]].At
	}
	return Between(prev, s.nodes[before].At)
}

func nameOf(parent string) string {
	if parent == Root {
		return "the surface"
	}
	return parent
}

func (s *Surface) depth(id string) int {
	d := 0
	for at := id; at != Root && d <= len(s.nodes); d++ {
		node, ok := s.nodes[at]
		if !ok {
			break
		}
		at = node.Parent
	}
	return d
}

func (s *Surface) subtreeHeight(id string) int {
	height := 1
	for _, child := range s.kids[id] {
		if h := 1 + s.subtreeHeight(child); h > height {
			height = h
		}
	}
	return height
}

func inHeight(node In) int {
	height := 1
	for _, child := range node.Children {
		if h := 1 + inHeight(child); h > height {
			height = h
		}
	}
	return height
}

func (s *Surface) add(node In, parent, before string) error {
	if err := goodID(node.ID); err != nil {
		return fmt.Errorf("add: %w", err)
	}
	if err := s.holder(parent); err != nil {
		return fmt.Errorf("add %s: %w", node.ID, err)
	}
	if depth := s.depth(parent) + inHeight(node); depth > MaxDepth {
		return fmt.Errorf("add %s: nesting depth %d exceeds limit %d", node.ID, depth, MaxDepth)
	}
	if err := check(node, map[string]bool{}); err != nil {
		return fmt.Errorf("add %s: %w", node.ID, err)
	}
	if err := s.clash(node, parent); err != nil {
		return fmt.Errorf("add %s: %w", node.ID, err)
	}
	if _, ok := s.nodes[node.ID]; !ok {
		if before != "" && !slices.Contains(s.kids[parent], before) {
			return fmt.Errorf("add %s: %s is not a child of %s", node.ID, before, nameOf(parent))
		}
	}
	return s.put(node, parent, before)
}

// clash refuses a node whose id the surface holds with other content, or under another parent.
func (s *Surface) clash(node In, parent string) error {
	if held, ok := s.nodes[node.ID]; ok {
		if held.Kind != node.Kind || held.Parent != parent || !reflect.DeepEqual(nonEmpty(held.Props), nonEmpty(node.Props)) {
			return fmt.Errorf("node %s exists with other content", node.ID)
		}
	}
	for _, child := range node.Children {
		if err := s.clash(child, node.ID); err != nil {
			return err
		}
	}
	return nil
}

func nonEmpty(props map[string]any) map[string]any {
	if len(props) == 0 {
		return nil
	}
	return props
}

func (s *Surface) put(node In, parent, before string) error {
	if _, ok := s.nodes[node.ID]; !ok {
		at, err := s.place(parent, before, "")
		if err != nil {
			return err
		}
		s.touch(node.ID)
		s.nodes[node.ID] = &Node{Kind: node.Kind, Props: nonEmpty(node.Props), Parent: parent, At: at}
		s.link(node.ID)
	}
	for _, child := range node.Children {
		if err := s.put(child, node.ID, ""); err != nil {
			return err
		}
	}
	return nil
}

// check refuses a node, or a node under it, whose kind or props the catalog does not take, or
// whose id repeats one of the node's own.
func check(node In, seen map[string]bool) error {
	if err := goodID(node.ID); err != nil {
		return err
	}
	if seen[node.ID] {
		return fmt.Errorf("node %s is given twice", node.ID)
	}
	seen[node.ID] = true
	kind, ok := catalog.Named(node.Kind)
	if !ok {
		return fmt.Errorf("node %s: %q is not a kind attn draws: one of %s", node.ID, node.Kind, strings.Join(Kinds, ", "))
	}
	if err := checkProps(kind, node.Props); err != nil {
		return fmt.Errorf("node %s: %w", node.ID, err)
	}
	if len(node.Children) > 0 && !kind.Children {
		return fmt.Errorf("node %s: a %s holds no children", node.ID, kind.Name)
	}
	for _, child := range node.Children {
		if err := check(child, seen); err != nil {
			return err
		}
	}
	return nil
}

func checkProps(kind catalog.Kind, props map[string]any) error {
	for _, prop := range kind.Props {
		if _, ok := props[prop.Name]; prop.Required && !ok {
			return fmt.Errorf("a %s needs %s", kind.Name, prop.Name)
		}
	}
	for _, name := range slices.Sorted(maps.Keys(props)) {
		value := props[name]
		if name == "actions" {
			if err := checkActions(kind, value); err != nil {
				return err
			}
			continue
		}
		prop, ok := propNamed(kind, name)
		if !ok {
			return fmt.Errorf("a %s takes no prop %s", kind.Name, name)
		}
		if err := checkValue(prop, value); err != nil {
			return fmt.Errorf("%s: %w", name, err)
		}
	}
	return nil
}

func propNamed(kind catalog.Kind, name string) (catalog.Prop, bool) {
	for _, props := range [][]catalog.Prop{kind.Props, catalog.Common} {
		for _, prop := range props {
			if prop.Name == name {
				return prop, true
			}
		}
	}
	return catalog.Prop{}, false
}

func checkValue(prop catalog.Prop, value any) error {
	switch prop.Type {
	case catalog.Flag:
		if _, ok := value.(bool); !ok {
			return fmt.Errorf("is true or false")
		}
	case catalog.Text:
		if _, ok := value.(string); !ok {
			return fmt.Errorf("is text")
		}
	case catalog.Bound:
		switch value.(type) {
		case string, json.Number, float64:
		default:
			return fmt.Errorf("is a number, or a size such as 300MB")
		}
	case catalog.Count:
		if number, ok := countOf(value); !ok || number < 1 || number != math.Trunc(number) {
			return fmt.Errorf("is a whole number above 0")
		}
	case catalog.Action:
		if text, ok := value.(string); !ok || text == "" {
			return fmt.Errorf("names an action")
		}
	case catalog.Date:
		if text, ok := value.(string); !ok || !isDay(text) {
			return fmt.Errorf("is a day as YYYY-MM-DD")
		}
	case catalog.Choice:
		if text, ok := value.(string); !ok || !slices.Contains(prop.Choices, text) {
			return fmt.Errorf("is one of %s", strings.Join(prop.Choices, ", "))
		}
	case catalog.Keys:
		keys, ok := value.(map[string]any)
		if !ok {
			return fmt.Errorf("maps each key to the action it runs, such as {\"Backspace\": \"delete\"}")
		}
		for key, action := range keys {
			if text, ok := action.(string); !ok || text == "" || key == "" {
				return fmt.Errorf("maps each key to the action it runs, such as {\"Backspace\": \"delete\"}")
			}
		}
	case catalog.TextList:
		items, ok := value.([]any)
		if !ok {
			return fmt.Errorf("is a list of text")
		}
		if prop.Required && len(items) == 0 {
			return fmt.Errorf("needs at least one entry")
		}
		for _, item := range items {
			if _, ok := item.(string); !ok {
				return fmt.Errorf("is a list of text")
			}
		}
	case catalog.Rows:
		rows, ok := value.([]any)
		if !ok {
			return fmt.Errorf("is a list of rows, each a list of text")
		}
		for _, row := range rows {
			cells, ok := row.([]any)
			if !ok {
				return fmt.Errorf("is a list of rows, each a list of text")
			}
			for _, cell := range cells {
				if _, ok := cell.(string); !ok {
					return fmt.Errorf("is a list of rows, each a list of text")
				}
			}
		}
	}
	return nil
}

func countOf(value any) (float64, bool) {
	switch value := value.(type) {
	case json.Number:
		number, err := value.Float64()
		return number, err == nil
	case float64:
		return value, true
	}
	return 0, false
}

func checkActions(kind catalog.Kind, value any) error {
	actions, ok := value.(map[string]any)
	if !ok {
		return fmt.Errorf("actions maps each event to the action it runs")
	}
	for event, action := range actions {
		if !slices.ContainsFunc(kind.Events, func(e catalog.Event) bool { return e.Name == event }) {
			var names []string
			for _, e := range kind.Events {
				names = append(names, e.Name)
			}
			if len(names) == 0 {
				return fmt.Errorf("a %s has no events", kind.Name)
			}
			return fmt.Errorf("a %s has no event %s: its events are %s", kind.Name, event, strings.Join(names, ", "))
		}
		if text, ok := action.(string); !ok || text == "" {
			return fmt.Errorf("actions.%s names an action", event)
		}
	}
	return nil
}

func (s *Surface) set(id string, props map[string]any) error {
	node, ok := s.nodes[id]
	if !ok {
		return fmt.Errorf("set: no node %s", id)
	}
	merged := map[string]any{}
	for k, v := range node.Props {
		merged[k] = v
	}
	for k, v := range props {
		if v == nil {
			delete(merged, k)
		} else {
			merged[k] = v
		}
	}
	kind, _ := catalog.Named(node.Kind)
	if err := checkProps(kind, merged); err != nil {
		return fmt.Errorf("set %s: %w", id, err)
	}
	s.touch(id)
	node.Props = nonEmpty(merged)
	return nil
}

func (s *Surface) text(id, mode, value string) error {
	node, ok := s.nodes[id]
	if !ok {
		return fmt.Errorf("text: no node %s", id)
	}
	if _, ok := propNamed(mustKind(node.Kind), "text"); !ok {
		return fmt.Errorf("text %s: a %s has no text", id, node.Kind)
	}
	switch mode {
	case "replace":
	case "append":
		was, _ := node.Props["text"].(string)
		value = was + value
	default:
		return fmt.Errorf("text %s: %q is not append or replace", id, mode)
	}
	return s.set(id, map[string]any{"text": value})
}

func mustKind(name string) catalog.Kind {
	kind, _ := catalog.Named(name)
	return kind
}

func (s *Surface) move(id, parent, before string) error {
	node, ok := s.nodes[id]
	if !ok {
		return fmt.Errorf("move: no node %s", id)
	}
	if err := s.holder(parent); err != nil {
		return fmt.Errorf("move %s: %w", id, err)
	}
	for at, steps := parent, 0; at != Root; steps++ {
		above, held := s.nodes[at]
		if at == id || !held || steps > len(s.nodes) {
			return fmt.Errorf("move %s: %s is %s itself or under it", id, parent, id)
		}
		at = above.Parent
	}
	if before == id {
		if node.Parent != parent {
			return fmt.Errorf("move %s: %s is not a child of %s", id, before, nameOf(parent))
		}
		return nil
	}
	if depth := s.depth(parent) + s.subtreeHeight(id); depth > MaxDepth {
		return fmt.Errorf("move %s: nesting depth %d exceeds limit %d", id, depth, MaxDepth)
	}
	at, err := s.place(parent, before, id)
	if err != nil {
		return fmt.Errorf("move %s: %w", id, err)
	}
	s.touch(id)
	s.unlink(id)
	node.Parent, node.At = parent, at
	s.link(id)
	return nil
}

func (s *Surface) del(id string) error {
	if _, ok := s.nodes[id]; !ok {
		return nil
	}
	for _, child := range slices.Clone(s.kids[id]) {
		_ = s.del(child)
	}
	s.touch(id)
	s.unlink(id)
	delete(s.nodes, id)
	delete(s.kids, id)
	return nil
}

// Replace makes the surface the nodes given, a program's whole surface. A node that stays keeps
// its position while its order among its siblings did not change, so the frame writes only what
// moved. A node the catalog does not take is left out, with the nodes under it.
func (s *Surface) Replace(raw json.RawMessage) []Refusal {
	var top []json.RawMessage
	if err := json.Unmarshal(raw, &top); err != nil {
		return []Refusal{{Reason: "nodes is a list of the surface's top nodes"}}
	}
	type want struct {
		node   In
		parent string
	}
	var refused []Refusal
	wanted := map[string]want{}
	order := map[string][]string{}
	var walk func(node In, parent string, depth int)
	walk = func(node In, parent string, depth int) {
		if depth > MaxDepth {
			refused = append(refused, Refusal{ID: node.ID, Reason: fmt.Sprintf("node %s: nesting depth %d exceeds limit %d", node.ID, depth, MaxDepth)})
			return
		}
		if err := check(In{ID: node.ID, Kind: node.Kind, Props: node.Props}, map[string]bool{}); err != nil {
			refused = append(refused, Refusal{ID: node.ID, Reason: err.Error()})
			return
		}
		if _, twice := wanted[node.ID]; twice {
			refused = append(refused, Refusal{ID: node.ID, Reason: fmt.Sprintf("node %s is given twice", node.ID)})
			return
		}
		if len(node.Children) > 0 && !mustKind(node.Kind).Children {
			refused = append(refused, Refusal{ID: node.ID, Reason: fmt.Sprintf("node %s: a %s holds no children", node.ID, node.Kind)})
			return
		}
		wanted[node.ID] = want{node, parent}
		order[parent] = append(order[parent], node.ID)
		for _, child := range node.Children {
			walk(child, node.ID, depth+1)
		}
	}
	for _, one := range top {
		var node In
		if err := decode(one, &node); err != nil {
			refused = append(refused, Refusal{Reason: fmt.Sprintf("a node is not {\"id\", \"k\", \"p\", \"c\"}: %v", err)})
			continue
		}
		walk(node, Root, 1)
	}
	placedBy := map[string][]string{}
	parents := slices.Sorted(maps.Keys(order))
	for _, parent := range parents {
		ids := order[parent]
		ats := make([]string, len(ids))
		for i, id := range ids {
			if held, ok := s.nodes[id]; ok && held.Parent == parent {
				ats[i] = held.At
			}
		}
		keep := increasing(ats)
		placed := make([]string, len(ids))
		for i := 0; i < len(ids); {
			if keep[i] {
				placed[i] = ats[i]
				i++
				continue
			}
			j := i
			for j < len(ids) && !keep[j] {
				j++
			}
			lo, hi := "", ""
			if i > 0 {
				lo = placed[i-1]
			}
			if j < len(ids) {
				hi = ats[j]
			}
			spread, err := Spread(lo, hi, j-i)
			if err != nil {
				return append(refused, Refusal{ID: ids[i], Reason: fmt.Sprintf("the surface was not changed: no position fits %s among its siblings: %v", ids[i], err)})
			}
			copy(placed[i:j], spread)
			i = j
		}
		placedBy[parent] = placed
	}
	for _, id := range slices.Sorted(maps.Keys(s.strays)) {
		s.order = append(s.order, id)
		s.before[id] = s.strays[id]
	}
	s.strays = map[string]*Node{}
	for _, id := range slices.Sorted(maps.Keys(s.nodes)) {
		if _, keep := wanted[id]; !keep {
			s.touch(id)
			delete(s.nodes, id)
		}
	}
	for _, parent := range parents {
		ids, placed := order[parent], placedBy[parent]
		for i, id := range ids {
			w := wanted[id]
			next := Node{Kind: w.node.Kind, Props: nonEmpty(w.node.Props), Parent: parent, At: placed[i]}
			held, ok := s.nodes[id]
			if ok && reflect.DeepEqual(*held, next) {
				continue
			}
			s.touch(id)
			s.nodes[id] = &next
		}
	}
	s.kids = map[string][]string{}
	for id, node := range s.nodes {
		s.kids[node.Parent] = append(s.kids[node.Parent], id)
	}
	for parent := range s.kids {
		s.sortKids(parent)
	}
	return refused
}

// increasing marks the longest run, in order, of present positions that already sort upward:
// the siblings that keep their position.
func increasing(ats []string) []bool {
	var tails []int
	prev := make([]int, len(ats))
	for i, at := range ats {
		prev[i] = -1
		if at == "" {
			continue
		}
		k := sort.Search(len(tails), func(k int) bool { return ats[tails[k]] >= at })
		if k > 0 {
			prev[i] = tails[k-1]
		}
		if k == len(tails) {
			tails = append(tails, i)
		} else {
			tails[k] = i
		}
	}
	keep := make([]bool, len(ats))
	if len(tails) > 0 {
		for i := tails[len(tails)-1]; i >= 0; i = prev[i] {
			keep[i] = true
		}
	}
	return keep
}

func isDay(text string) bool {
	_, err := time.Parse(time.DateOnly, text)
	return err == nil
}
