package main

import (
	"errors"
	"flag"
	"fmt"
	"maps"
	"os"
	"os/exec"
	"path"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/BurntSushi/toml"
)

const usage = `usage: go run ./scripts/rust-catchup [-to REV] [-summary] [PACKAGE...]

Shows what main has changed, since the commit that rust/converted.toml names, in
the Go that rust/ is converted from: how many days that commit is behind, then
for each package its commits, its tests that changed and the diff to port.
Fetch origin first. With packages named, shows only those.

`

const converted = "rust/converted.toml"

type list struct {
	Commit   string
	Packages []string
	Files    []string
}

type change struct {
	added, removed int
	files          []string
	tests          []string
	unlisted       []string
}

func main() {
	to := flag.String("to", "origin/main", "compare with this `revision`")
	summary := flag.Bool("summary", false, "leave the diffs out")
	flag.Usage = func() {
		fmt.Fprint(os.Stderr, usage)
		flag.PrintDefaults()
	}
	flag.Parse()
	if err := show(*to, *summary, flag.Args()); err != nil {
		fmt.Fprintln(os.Stderr, "rust-catchup:", err)
		os.Exit(1)
	}
}

func show(to string, summary bool, only []string) error {
	root, err := git("rev-parse", "--show-toplevel")
	if err != nil {
		return err
	}
	if err := os.Chdir(strings.TrimSpace(root)); err != nil {
		return err
	}
	var from list
	read, err := toml.DecodeFile(converted, &from)
	if err != nil {
		return err
	}
	if unknown := read.Undecoded(); len(unknown) > 0 {
		return fmt.Errorf("%s has unknown keys: %v", converted, unknown)
	}
	if _, err := git("merge-base", "--is-ancestor", from.Commit, to); err != nil {
		return fmt.Errorf("commit %s in %s is not in the history of %s", from.Commit, converted, to)
	}
	if err := from.check(to); err != nil {
		return err
	}
	behind, err := daysBetween(from.Commit, to)
	if err != nil {
		return err
	}
	changes, err := from.changes(to)
	if err != nil {
		return err
	}
	base, _ := git("log", "-1", "--format=%h of %cs", from.Commit)
	tip, _ := git("log", "-1", "--format=%h of %cs", to)
	fmt.Printf("%s is converted, %.1f days behind %s (%s)\n", strings.TrimSpace(base), behind, to, strings.TrimSpace(tip))
	if len(changes) == 0 {
		fmt.Println("nothing to port")
	}
	total := change{}
	for _, name := range slices.Sorted(maps.Keys(changes)) {
		c := changes[name]
		total.added += c.added
		total.removed += c.removed
		if len(only) > 0 && !slices.Contains(only, name) {
			continue
		}
		if err := c.print(name, from.Commit, to, summary); err != nil {
			return err
		}
	}
	fmt.Printf("\nin all +%d -%d lines of listed Go\n", total.added, total.removed)
	return nil
}

func (l list) holds(file string) bool {
	return slices.Contains(l.Packages, path.Dir(file)) || slices.Contains(l.Files, file)
}

func (l list) check(to string) error {
	var problems []error
	for _, listed := range slices.Concat(l.Packages, l.Files) {
		_, before := git("cat-file", "-e", l.Commit+":"+listed)
		_, after := git("cat-file", "-e", to+":"+listed)
		if before != nil && after != nil {
			problems = append(problems, fmt.Errorf("%s lists %s, which is neither in %s nor in %s", converted, listed, l.Commit, to))
		}
	}
	return errors.Join(problems...)
}

func (l list) changes(to string) (map[string]*change, error) {
	packages := map[string]bool{}
	for _, listed := range l.Packages {
		packages[listed] = true
	}
	for _, file := range l.Files {
		packages[path.Dir(file)] = true
	}
	args := []string{"diff", "--numstat", "--no-renames", l.Commit, to, "--"}
	out, err := git(append(args, slices.Sorted(maps.Keys(packages))...)...)
	if err != nil {
		return nil, err
	}
	added, err := git("diff", "--name-only", "--no-renames", "--diff-filter=A", l.Commit, to)
	if err != nil {
		return nil, err
	}
	isNew := strings.Split(added, "\n")
	changes := map[string]*change{}
	for line := range strings.Lines(out) {
		fields := strings.Split(strings.TrimSpace(line), "\t")
		file := fields[2]
		name := path.Dir(file)
		if !packages[name] {
			continue
		}
		c := changes[name]
		if c == nil {
			c = &change{}
		}
		switch {
		case strings.HasSuffix(file, "_test.go"):
			c.tests = append(c.tests, path.Base(file))
		case l.holds(file):
			more, _ := strconv.Atoi(fields[0])
			less, _ := strconv.Atoi(fields[1])
			c.added += more
			c.removed += less
			c.files = append(c.files, file)
		case slices.Contains(isNew, file):
			c.unlisted = append(c.unlisted, path.Base(file))
		}
		changes[name] = c
	}
	maps.DeleteFunc(changes, func(_ string, c *change) bool { return len(c.files) == 0 && len(c.unlisted) == 0 && len(c.tests) == 0 })
	return changes, nil
}

func (c *change) print(name, from, to string, summary bool) error {
	fmt.Printf("\n== %s  +%d -%d\n", name, c.added, c.removed)
	if len(c.files) > 0 {
		between := append([]string{from + ".." + to, "--"}, c.files...)
		commits, err := git(append([]string{"log", "--reverse", "--no-merges", "--format=  %h %cs %s"}, between...)...)
		if err != nil {
			return err
		}
		fmt.Print(commits)
	}
	if len(c.unlisted) > 0 {
		fmt.Printf("  new files that %s does not list: %s\n", converted, strings.Join(c.unlisted, " "))
	}
	if len(c.tests) > 0 {
		fmt.Printf("  tests changed: %s\n", strings.Join(c.tests, " "))
	}
	if summary || len(c.files) == 0 {
		return nil
	}
	diff, err := git(append([]string{"diff", "--no-renames", from, to, "--"}, c.files...)...)
	if err != nil {
		return err
	}
	fmt.Print("\n", diff)
	return nil
}

func daysBetween(from, to string) (float64, error) {
	var at [2]int64
	for i, rev := range []string{from, to} {
		out, err := git("log", "-1", "--format=%ct", rev)
		if err != nil {
			return 0, err
		}
		if at[i], err = strconv.ParseInt(strings.TrimSpace(out), 10, 64); err != nil {
			return 0, err
		}
	}
	return time.Duration((at[1]-at[0])*int64(time.Second)).Hours() / 24, nil
}

func git(args ...string) (string, error) {
	cmd := exec.Command("git", args...)
	var stderr strings.Builder
	cmd.Stderr = &stderr
	out, err := cmd.Output()
	if err != nil {
		return "", fmt.Errorf("git %s: %w: %s", args[0], err, strings.TrimSpace(stderr.String()))
	}
	return string(out), nil
}
