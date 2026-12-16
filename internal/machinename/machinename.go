package machinename

import (
	"fmt"
	"slices"
	"strings"
)

// HomeName names the home, wherever it runs.
const HomeName = "home"

type Machine struct {
	ID   string
	Name string
	Home bool
}

type Unknown struct {
	Text  string
	Names []string
}

func (e *Unknown) Error() string {
	return fmt.Sprintf("no machine %q; machines: %s", e.Text, strings.Join(e.Names, ", "))
}

type Shared struct {
	Text string
	IDs  []string
}

func (e *Shared) Error() string {
	return fmt.Sprintf("%q names more than one machine: %s; name one by its id", e.Text, strings.Join(e.IDs, ", "))
}

func Read(text string, machines []Machine) (Machine, error) {
	text = strings.TrimSpace(text)
	if home := slices.IndexFunc(machines, func(m Machine) bool { return m.Home }); home >= 0 && strings.EqualFold(text, HomeName) {
		return machines[home], nil
	}
	var found []Machine
	for _, m := range machines {
		if holds(m, text) && !slices.ContainsFunc(found, func(f Machine) bool { return f.ID == m.ID }) {
			found = append(found, m)
		}
	}
	switch len(found) {
	case 1:
		return found[0], nil
	case 0:
		return Machine{}, &Unknown{Text: text, Names: names(machines)}
	}
	ids := make([]string, len(found))
	for i, m := range found {
		ids[i] = m.ID
	}
	return Machine{}, &Shared{Text: text, IDs: ids}
}

func holds(m Machine, text string) bool {
	return m.ID == text || m.Name != "" && strings.EqualFold(m.Name, text)
}

func names(machines []Machine) []string {
	out := []string{HomeName}
	for _, m := range machines {
		if m.Name != "" && !slices.ContainsFunc(out, func(n string) bool { return strings.EqualFold(n, m.Name) }) {
			out = append(out, m.Name)
		}
	}
	return out
}

type MachinePath struct {
	Machine Machine
	Rest    string
}

var schemes = []string{"http", "https", "mailto", "attn", "file"}

func ReadPath(text string, machines []Machine) (path MachinePath, ok bool, err error) {
	lower := strings.ToLower(text)
	if slices.ContainsFunc(schemes, func(s string) bool { return strings.HasPrefix(lower, s+":") }) {
		return MachinePath{}, false, nil
	}
	name := longestLabel(text, machines)
	if name == "" {
		name, _, _ = strings.Cut(text, ":")
		if name == "" || name == text || strings.Contains(name, "/") {
			return MachinePath{}, false, nil
		}
	}
	rest := text[len(name)+1:]
	if !isPath(rest) {
		return MachinePath{}, false, nil
	}
	m, err := Read(text[:len(name)], machines)
	if err != nil {
		return MachinePath{}, true, err
	}
	return MachinePath{Machine: m, Rest: rest}, true, nil
}

func longestLabel(text string, machines []Machine) string {
	longest := ""
	for _, m := range machines {
		for _, label := range []string{m.ID, m.Name, homeLabel(m)} {
			if label != "" && len(label) > len(longest) && len(text) > len(label) && text[len(label)] == ':' && strings.EqualFold(text[:len(label)], label) {
				longest = label
			}
		}
	}
	return longest
}

func homeLabel(m Machine) string {
	if m.Home {
		return HomeName
	}
	return ""
}

func isPath(rest string) bool {
	return strings.HasPrefix(rest, "/") || rest == "~" || strings.HasPrefix(rest, "~/")
}
