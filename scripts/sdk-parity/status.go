package main

import (
	"errors"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"text/tabwriter"

	"github.com/victorarias/attn/internal/sdkparity"
)

var inForceStatuses = []sdkparity.Status{sdkparity.Ported, sdkparity.Passthrough, sdkparity.NotApplicable}

type familyCount struct {
	statuses    map[sdkparity.Status]int
	unexercised int
	scenarios   int
	inForce     int
}

func statusCommand(args []string) error {
	flags := flag.NewFlagSet("status", flag.ContinueOnError)
	only := flags.String("family", "", "show one family")
	listRows := flags.Bool("rows", false, "list each row with its status and how many recordings exercise it")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if *only != "" && !slices.Contains(sdkparity.Families, *only) {
		return fmt.Errorf("%s is not a family; the families are %s", *only, strings.Join(sdkparity.Families, ", "))
	}
	m, err := loadManifest()
	if err != nil {
		return err
	}
	if len(m.Rows) == 0 {
		return errors.New("corpus/manifest.json is missing; run sdk-parity manifest <sdk-version>")
	}
	files, err := classificationFiles()
	if err != nil {
		return err
	}
	c := sdkparity.Classify(m, files)
	problems := c.Problems
	exercisedBy := map[string]int{}
	counts := map[string]*familyCount{}
	count := func(family string) *familyCount {
		if counts[family] == nil {
			counts[family] = &familyCount{statuses: map[sdkparity.Status]int{}}
		}
		return counts[family]
	}
	names, err := allScenarios()
	if err != nil {
		return err
	}
	recordings := os.DirFS(filepath.Join(corpusDir(), "recordings"))
	for _, name := range names {
		path := filepath.Join(corpusDir(), "scenarios", filepath.FromSlash(name)+".json")
		data, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		sc, err := sdkparity.ParseScenario(path, data, m)
		if err != nil {
			return err
		}
		fc := count(sc.Family())
		fc.scenarios++
		r, err := sdkparity.ReadRecording(recordings, name)
		if err != nil {
			continue
		}
		inForce := true
		for _, id := range m.Exercised(sc, r) {
			if !sdkparity.IsProbe(name) {
				exercisedBy[id]++
			}
			if !m.Declares(id) {
				problems = append(problems, fmt.Sprintf("recordings/%s exercises %s, which the manifest lacks; run sdk-parity manifest %s", name, id, m.SDK))
			}
			status, ok := c.Status(id)
			inForce = inForce && ok && slices.Contains(inForceStatuses, status)
		}
		if inForce {
			fc.inForce++
		}
	}
	fixtures, err := fixtureRecordings()
	if err != nil {
		return err
	}
	for name, r := range fixtures {
		for _, id := range m.RowsOf(sdkparity.Observe(r)) {
			exercisedBy[id]++
			if !m.Declares(id) {
				problems = append(problems, fmt.Sprintf("fixtures/%s exercises %s, which the manifest lacks; run sdk-parity manifest %s", name, id, m.SDK))
			}
		}
	}
	ids := make([]string, 0, len(c.Rows))
	for id, l := range c.Rows {
		fc := count(l.Family)
		fc.statuses[l.Status]++
		if l.Status == sdkparity.Planned && sdkparity.Exercisable(id) && exercisedBy[id] == 0 {
			fc.unexercised++
		}
		ids = append(ids, id)
	}
	sort.Strings(ids)
	for _, p := range problems {
		fmt.Println("problem: " + p)
	}
	w := tabwriter.NewWriter(os.Stdout, 0, 0, 2, ' ', tabwriter.AlignRight)
	fmt.Fprintln(w, "family\trows\tplanned\tported\tpassthrough\tnot-ported\tnot-applicable\tunexercised\tscenarios\tin force\t")
	total := familyCount{statuses: map[sdkparity.Status]int{}}
	for _, family := range sdkparity.Families {
		if *only != "" && family != *only {
			continue
		}
		fc := count(family)
		rows := 0
		cells := []string{family, ""}
		for _, s := range sdkparity.Statuses {
			rows += fc.statuses[s]
			total.statuses[s] += fc.statuses[s]
			cells = append(cells, fmt.Sprint(fc.statuses[s]))
		}
		cells[1] = fmt.Sprint(rows)
		cells = append(cells, fmt.Sprint(fc.unexercised), fmt.Sprint(fc.scenarios), fmt.Sprint(fc.inForce))
		total.unexercised += fc.unexercised
		total.scenarios += fc.scenarios
		total.inForce += fc.inForce
		fmt.Fprintln(w, strings.Join(cells, "\t")+"\t")
	}
	if *only == "" {
		cells := []string{"total", fmt.Sprint(len(c.Rows))}
		for _, s := range sdkparity.Statuses {
			cells = append(cells, fmt.Sprint(total.statuses[s]))
		}
		cells = append(cells, fmt.Sprint(total.unexercised), fmt.Sprint(total.scenarios), fmt.Sprint(total.inForce))
		fmt.Fprintln(w, strings.Join(cells, "\t")+"\t")
	}
	if err := w.Flush(); err != nil {
		return err
	}
	if *listRows {
		w := tabwriter.NewWriter(os.Stdout, 0, 0, 2, ' ', 0)
		fmt.Fprintln(w)
		for _, id := range ids {
			l := c.Rows[id]
			if *only != "" && l.Family != *only {
				continue
			}
			exercised := ""
			if sdkparity.Exercisable(id) {
				exercised = fmt.Sprintf("exercised by %d", exercisedBy[id])
			}
			fmt.Fprintf(w, "%s\t%s\t%s\t%s\t%s\n", id, l.Family, l.Status, exercised, l.Detail)
		}
		if err := w.Flush(); err != nil {
			return err
		}
	}
	if len(problems) > 0 {
		return fmt.Errorf("%d problems", len(problems))
	}
	return nil
}

// fixtureRecordings reads each recorded fixture: the CLI's answers to control requests the reference never sends.
func fixtureRecordings() (map[string]sdkparity.Recording, error) {
	root := filepath.Join(corpusDir(), "fixtures")
	metas, err := filepath.Glob(filepath.Join(root, "*", "*", "meta.json"))
	if err != nil {
		return nil, err
	}
	fixtures := map[string]sdkparity.Recording{}
	for _, meta := range metas {
		dir := filepath.Dir(meta)
		r, err := sdkparity.ReadRecording(os.DirFS(dir), ".")
		if err != nil {
			return nil, err
		}
		rel, _ := filepath.Rel(root, dir)
		fixtures[filepath.ToSlash(rel)] = r
	}
	return fixtures, nil
}

func classificationFiles() (map[string][]byte, error) {
	paths, err := filepath.Glob(filepath.Join(corpusDir(), "classification", "*.txt"))
	if err != nil {
		return nil, err
	}
	files := map[string][]byte{}
	for _, p := range paths {
		data, err := os.ReadFile(p)
		if err != nil {
			return nil, err
		}
		files[strings.TrimSuffix(filepath.Base(p), ".txt")] = data
	}
	return files, nil
}
