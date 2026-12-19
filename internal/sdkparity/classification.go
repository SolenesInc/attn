package sdkparity

import (
	"bufio"
	"bytes"
	"fmt"
	"slices"
	"sort"
	"strings"
	"unicode"
)

type Status string

const (
	Planned       Status = "planned"
	Ported        Status = "ported"
	Passthrough   Status = "passthrough"
	NotPorted     Status = "not-ported"
	NotApplicable Status = "not-applicable"
)

var Statuses = []Status{Planned, Ported, Passthrough, NotPorted, NotApplicable}

type ClassLine struct {
	Family  string
	Line    int
	Pattern string
	Status  Status
	Detail  string
}

func (l ClassLine) String() string {
	return fmt.Sprintf("classification/%s.txt:%d", l.Family, l.Line)
}

func (l ClassLine) glob() bool { return strings.Contains(l.Pattern, "*") }

func (l ClassLine) matches(id string) bool {
	if !l.glob() {
		return l.Pattern == id
	}
	parts := strings.Split(l.Pattern, "*")
	rest, ok := strings.CutPrefix(id, parts[0])
	if !ok {
		return false
	}
	for _, part := range parts[1 : len(parts)-1] {
		i := strings.Index(rest, part)
		if i < 0 {
			return false
		}
		rest = rest[i+len(part):]
	}
	return strings.HasSuffix(rest, parts[len(parts)-1])
}

// A Classification holds each manifest row's line, and the scenarios a scenario:<family>/<name> line leaves planned:
// recorded behaviour the port does not match yet, kept out of force until the port's fix deletes the line.
type Classification struct {
	Rows             map[string]ClassLine
	PlannedScenarios map[string]ClassLine
	Problems         []string
}

const scenarioLinePrefix = "scenario:"

// InForce reports whether r runs on rows the port does not leave planned: every row it exercises is ported, passed
// through or not applicable.
func (c Classification) InForce(m Manifest, sc Scenario, r Recording) bool {
	if _, planned := c.PlannedScenarios[sc.Name]; planned {
		return false
	}
	for _, id := range m.Exercised(sc, r) {
		status, ok := c.Status(id)
		if !ok || !slices.Contains(inForceStatuses, status) {
			return false
		}
	}
	return true
}

var inForceStatuses = []Status{Ported, Passthrough, NotApplicable}

func (c Classification) Status(id string) (Status, bool) {
	l, ok := c.Rows[id]
	return l.Status, ok
}

func (c *Classification) problem(format string, args ...any) {
	c.Problems = append(c.Problems, fmt.Sprintf(format, args...))
}

func Classify(m Manifest, files map[string][]byte) Classification {
	c := Classification{Rows: map[string]ClassLine{}, PlannedScenarios: map[string]ClassLine{}}
	var lines []ClassLine
	families := make([]string, 0, len(files))
	for family := range files {
		families = append(families, family)
	}
	sort.Strings(families)
	for _, family := range families {
		if !slices.Contains(Families, family) {
			c.problem("classification/%s.txt: %s is not a family, so its rows have no scenario folder or port child; the families are %s", family, family, strings.Join(Families, ", "))
		}
		lines = append(lines, c.parse(family, files[family])...)
	}
	exact := map[string][]ClassLine{}
	var globs []ClassLine
	for _, l := range lines {
		name, isScenario := strings.CutPrefix(l.Pattern, scenarioLinePrefix)
		switch {
		case isScenario && (l.Status != Planned || !strings.HasPrefix(name, l.Family+"/")):
			c.problem("%s: a scenario line names one of its family's scenarios and leaves it planned", l)
		case isScenario && c.PlannedScenarios[name].Pattern != "":
			c.problem("%s: %s is planned twice", l, name)
		case isScenario:
			c.PlannedScenarios[name] = l
		case l.glob():
			globs = append(globs, l)
		case !m.Declares(l.Pattern):
			c.problem("%s: %s is not a row of the SDK %s manifest; delete the line", l, l.Pattern, m.SDK)
		default:
			exact[l.Pattern] = append(exact[l.Pattern], l)
		}
	}
	used := make([]bool, len(globs))
	for _, row := range m.Rows {
		if strings.ContainsFunc(row.ID, unicode.IsSpace) {
			c.problem("%s holds whitespace, so no exact classification line can name it; the manifest builder must escape it", row.ID)
		}
		matched := exact[row.ID]
		if len(matched) == 0 {
			for i, g := range globs {
				if g.matches(row.ID) {
					matched = append(matched, g)
					used[i] = true
				}
			}
		}
		switch len(matched) {
		case 0:
			c.problem("%s has no classification line; add it to the family file that owns it", row.ID)
		case 1:
			c.Rows[row.ID] = matched[0]
		default:
			var at []string
			for _, l := range matched {
				at = append(at, l.String()+" "+l.Pattern)
			}
			c.problem("%s is classified by %d lines, %s; keep one", row.ID, len(matched), strings.Join(at, ", "))
		}
	}
	for i, g := range globs {
		if !used[i] && !slices.ContainsFunc(m.Rows, func(r ManifestRow) bool { return g.matches(r.ID) }) {
			c.problem("%s: %s matches no row of the SDK %s manifest; delete the line", g, g.Pattern, m.SDK)
		}
	}
	return c
}

func (c *Classification) parse(family string, data []byte) []ClassLine {
	var lines []ClassLine
	scanner := bufio.NewScanner(bytes.NewReader(data))
	for n := 1; scanner.Scan(); n++ {
		text := strings.TrimSpace(scanner.Text())
		if text == "" || strings.HasPrefix(text, "#") {
			continue
		}
		fields := strings.Fields(text)
		l := ClassLine{Family: family, Line: n, Pattern: fields[0]}
		if len(fields) > 1 {
			l.Status = Status(fields[1])
		}
		if len(fields) > 2 {
			l.Detail = strings.Join(fields[2:], " ")
		}
		switch {
		case !slices.Contains(Statuses, l.Status):
			c.problem("%s: %q is not a status; the statuses are planned, ported, passthrough, not-ported and not-applicable", l, l.Status)
		case l.Status == Ported && l.glob():
			c.problem("%s: a ported line names one row, not a glob", l)
		case l.Status == Ported && len(fields) != 3:
			c.problem("%s: a ported line ends with the one Go identifier that implements the row", l)
		case l.Status != Planned && l.Detail == "":
			c.problem("%s: a %s line needs its reason", l, l.Status)
		default:
			lines = append(lines, l)
		}
	}
	return lines
}
