package main

import (
	"bufio"
	"bytes"
	"errors"
	"fmt"
	"go/ast"
	"go/build"
	"go/parser"
	"go/token"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"sort"
	"strconv"
	"strings"

	"github.com/victorarias/attn/testhistory"
)

const recipeList = "scripts/landing-tests"

func gitOutput(args ...string) ([]byte, error) {
	out, err := exec.Command("git", args...).Output()
	var exitErr *exec.ExitError
	if errors.As(err, &exitErr) {
		return out, fmt.Errorf("git %s: %s", strings.Join(args, " "), strings.TrimSpace(string(exitErr.Stderr)))
	}
	return out, err
}

func repoRoot() (string, error) {
	return git("rev-parse", "--show-toplevel")
}

type tree struct {
	revision string
}

var worktree = tree{}

func (t tree) read(path string) ([]byte, error) {
	if t.revision == "" {
		root, err := repoRoot()
		if err != nil {
			return nil, err
		}
		return os.ReadFile(filepath.Join(root, path))
	}
	return gitOutput("show", t.revision+":"+path)
}

func (t tree) recipes() (testhistory.RecipeList, error) {
	text, err := t.read(recipeList)
	if err != nil {
		return testhistory.RecipeList{}, err
	}
	return testhistory.ParseRecipeList(string(text))
}

var goTestFunc = regexp.MustCompile(`^func (Test\w*)\(`)

var goTestName = regexp.MustCompile(`^Test(?:[^a-z]\w*)?$`)

func isGoTest(name string) bool {
	return goTestName.MatchString(name) && name != "TestMain"
}

func (t tree) inventory() (testhistory.Inventory, error) {
	inventory := testhistory.Inventory{}
	args := []string{"grep", "-n"}
	if t.revision == "" {
		args = append(args, "--untracked", "-E", `^func Test`)
	} else {
		args = append(args, "-E", `^func Test`, t.revision)
	}
	out, err := exec.Command("git", append(args, "--", "*_test.go")...).Output()
	var exitErr *exec.ExitError
	if err != nil && !(errors.As(err, &exitErr) && exitErr.ExitCode() == 1) {
		return nil, fmt.Errorf("git grep for Go tests: %v", err)
	}
	constrained, err := t.constrainedTestFiles()
	if err != nil {
		return nil, err
	}
	builds := map[string]bool{}
	for _, line := range strings.Split(string(out), "\n") {
		if t.revision != "" {
			line = strings.TrimPrefix(line, t.revision+":")
		}
		file, rest, ok := strings.Cut(line, ":")
		if !ok || !goTestFile(file) {
			continue
		}
		if _, seen := builds[file]; !seen {
			if builds[file], err = t.buildsHere(file, constrained[file]); err != nil {
				return nil, err
			}
		}
		_, source, _ := strings.Cut(rest, ":")
		if match := goTestFunc.FindStringSubmatch(source); match != nil && isGoTest(match[1]) {
			unit := goUnit(file, match[1])
			inventory[unit] = inventory[unit] || builds[file]
		}
	}
	for _, crates := range []string{"native/crates/", "rust/"} {
		files, err := t.files(crates)
		if err != nil {
			return nil, err
		}
		for _, file := range files {
			for _, unit := range testhistory.CargoTestUnits(file) {
				inventory[unit] = true
			}
		}
	}
	for unit := range testhistory.CargoSuiteWorkspaces {
		inventory[unit] = true
	}
	files, err := t.files(testhistory.TestWorldTests)
	if err != nil {
		return nil, err
	}
	for _, file := range files {
		source, err := t.read(file)
		if err != nil {
			return nil, err
		}
		for _, test := range testhistory.TestWorldTestsIn(file, string(source)) {
			inventory[test.Unit] = true
		}
	}
	return inventory, nil
}

func (t tree) rustCrates() (map[string]bool, error) {
	files, err := t.files("rust/")
	if err != nil {
		return nil, err
	}
	crates := map[string]bool{}
	for _, file := range files {
		if folder, ok := strings.CutSuffix(file, "/Cargo.toml"); ok {
			crates[strings.TrimPrefix(folder, "rust/")] = true
		}
	}
	return crates, nil
}

func (t tree) constrainedTestFiles() (map[string]bool, error) {
	args := []string{"grep", "-l"}
	if t.revision == "" {
		args = append(args, "--untracked", "-E", `^//go:build `)
	} else {
		args = append(args, "-E", `^//go:build `, t.revision)
	}
	out, err := exec.Command("git", append(args, "--", "*_test.go")...).Output()
	var exitErr *exec.ExitError
	if err != nil && !(errors.As(err, &exitErr) && exitErr.ExitCode() == 1) {
		return nil, fmt.Errorf("git grep for build constraints: %v", err)
	}
	files := map[string]bool{}
	for _, file := range strings.Fields(string(out)) {
		files[strings.TrimPrefix(file, t.revision+":")] = true
	}
	return files, nil
}

func (t tree) buildsHere(file string, constrained bool) (bool, error) {
	context := build.Default
	context.OpenFile = func(path string) (io.ReadCloser, error) {
		if !constrained {
			return io.NopCloser(strings.NewReader("package p\n")), nil
		}
		data, err := t.read(path)
		return io.NopCloser(bytes.NewReader(data)), err
	}
	return context.MatchFile(filepath.Dir(file), filepath.Base(file))
}

func goTestFile(path string) bool {
	if !strings.HasSuffix(path, "_test.go") {
		return false
	}
	for _, dir := range strings.Split(filepath.Dir(path), "/") {
		if dir == "testdata" || strings.HasPrefix(dir, "_") || strings.HasPrefix(dir, ".") && dir != "." {
			return false
		}
	}
	return true
}

func goUnit(file, test string) string {
	dir := filepath.Dir(file)
	if dir == "." {
		return "go . " + test
	}
	return "go ./" + dir + " " + test
}

func (t tree) files(prefix string) ([]string, error) {
	var out []byte
	var err error
	if t.revision == "" {
		out, err = gitOutput("ls-files", "--cached", "--others", "--exclude-standard", "--", prefix)
	} else {
		out, err = gitOutput("ls-tree", "-r", "--name-only", t.revision, "--", prefix)
	}
	return strings.Fields(string(out)), err
}

type change struct {
	paths []string
	tests []string
}

func changesBetween(base string, head tree) (change, error) {
	diffArgs := []string{base}
	if head.revision != "" {
		diffArgs = append(diffArgs, head.revision)
	}
	names, err := gitOutput(append(append([]string{"diff", "--name-only"}, diffArgs...), "--")...)
	if err != nil {
		return change{}, err
	}
	changed := change{paths: strings.Fields(string(names))}
	added := map[string][]lineRange{}
	if head.revision == "" {
		untracked, err := gitOutput("ls-files", "--others", "--exclude-standard")
		if err != nil {
			return change{}, err
		}
		for _, path := range strings.Fields(string(untracked)) {
			changed.paths = append(changed.paths, path)
			added[path] = []lineRange{{1, 1 << 30}}
		}
	}
	hunks, err := gitOutput(append(append([]string{"diff", "-U0", "--no-renames", "--dst-prefix=b/", "--diff-filter=d"}, diffArgs...), "--", "*_test.go", testhistory.TestWorldTests)...)
	if err != nil {
		return change{}, err
	}
	for path, ranges := range changedLines(hunks) {
		added[path] = append(added[path], ranges...)
	}
	tests := map[string]bool{}
	for path, ranges := range added {
		inTestWorld := strings.HasPrefix(path, testhistory.TestWorldTests)
		if !inTestWorld && !goTestFile(path) {
			continue
		}
		source, err := head.read(path)
		if err != nil {
			return change{}, err
		}
		if inTestWorld {
			for _, test := range testhistory.TestWorldTestsIn(path, string(source)) {
				if touches(ranges, test.First, test.Last) {
					tests[test.Unit] = true
				}
			}
			continue
		}
		for _, name := range testsTouching(path, source, ranges) {
			tests[goUnit(path, name)] = true
		}
	}
	changed.tests = keys(tests)
	return changed, nil
}

func keys[V any](set map[string]V) []string {
	list := make([]string, 0, len(set))
	for key := range set {
		list = append(list, key)
	}
	sort.Strings(list)
	return list
}

type lineRange struct{ first, last int }

var hunkHeader = regexp.MustCompile(`^@@ -\S+ \+(\d+)(?:,(\d+))? @@`)

func changedLines(diff []byte) map[string][]lineRange {
	ranges := map[string][]lineRange{}
	var path string
	scanner := bufio.NewScanner(strings.NewReader(string(diff)))
	scanner.Buffer(make([]byte, 0, 64*1024), len(diff)+1)
	for scanner.Scan() {
		line := scanner.Text()
		if name, ok := strings.CutPrefix(line, "+++ b/"); ok {
			path = name
			continue
		}
		match := hunkHeader.FindStringSubmatch(line)
		if match == nil || path == "" {
			continue
		}
		first, _ := strconv.Atoi(match[1])
		count := 1
		if match[2] != "" {
			count, _ = strconv.Atoi(match[2])
		}
		ranges[path] = append(ranges[path], lineRange{first, first + max(count, 1) - 1})
	}
	return ranges
}

func testsTouching(path string, source []byte, ranges []lineRange) []string {
	files := token.NewFileSet()
	file, err := parser.ParseFile(files, path, source, parser.SkipObjectResolution)
	if err != nil {
		return nil
	}
	var tests []string
	for _, decl := range file.Decls {
		function, ok := decl.(*ast.FuncDecl)
		if !ok || function.Recv != nil || !isGoTest(function.Name.Name) {
			continue
		}
		start, end := files.Position(function.Pos()).Line, files.Position(function.End()).Line
		if touches(ranges, start, end) {
			tests = append(tests, function.Name.Name)
		}
	}
	return tests
}

func touches(ranges []lineRange, first, last int) bool {
	return slices.ContainsFunc(ranges, func(changed lineRange) bool { return changed.first <= last && changed.last >= first })
}

func selectionKey() testhistory.CostKey {
	return testhistory.CostKey{Lane: testhistory.Lane{OS: runtime.GOOS, Arch: runtime.GOARCH}, Machine: machineClass()}
}
