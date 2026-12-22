package prompts

import (
	"slices"
	"strings"
)

type Hint struct {
	Family  string
	Setting string
	Shell   string
	Tool    string
}

type Hints struct {
	Leads []Hint
	Rows  []Hint
}

func ShellHint(h Hint) string { return h.Shell }
func ToolHint(h Hint) string  { return h.Tool }

func (h Hints) Static(spelling func(Hint) string) string {
	return h.render(spelling, func(hint Hint) bool { return hint.Setting == "" })
}

func (h Hints) render(spelling func(Hint) string, shown func(Hint) bool) string {
	texts := func(hints []Hint, separator string) string {
		var out []string
		for _, hint := range hints {
			if text := spelling(hint); text != "" && shown(hint) {
				out = append(out, text)
			}
		}
		return strings.Join(out, separator)
	}
	return strings.TrimSpace(texts(h.Leads, " ") + "\n\n" + texts(h.Rows, "\n"))
}

func HintSettings() []string {
	var keys []string
	for _, hint := range catalogHints.Rows {
		if hint.Setting != "" && !slices.Contains(keys, hint.Setting) {
			keys = append(keys, hint.Setting)
		}
	}
	slices.Sort(keys)
	return keys
}

func (l Launch) ShellHints() string { return catalogHints.ForLaunch(l) }

func (h Hints) ForLaunch(l Launch) string {
	h.Leads = slices.DeleteFunc(slices.Clone(h.Leads), func(lead Hint) bool { return lead.Family == "ask" })
	return h.render(ShellHint, func(hint Hint) bool {
		switch {
		case l.AgentTools && hint.Tool != "":
			return false
		case hint.Family == "ask":
			return l.Asks
		case hint.Family == "vent":
			return l.Vent
		}
		return hint.Setting == "" || l.on(hint.Setting)
	})
}

func AttnMap(throughTools bool) string {
	if throughTools {
		return RenderText("session", "attn-map-tools", Values{toolHints.Name: catalogHints.Static(ToolHint)})
	}
	return RenderText("session", "attn-map", Values{shellHints.Name: catalogHints.Static(ShellHint)})
}
