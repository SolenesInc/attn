package main

import (
	"bufio"
	"bytes"
	"errors"
	"flag"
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
	"slices"
	"sort"
	"strconv"
	"strings"

	"github.com/victorarias/attn/testhistory"
)

const testWorldTests = "rust/attn-testworld/tests/wire/"

var (
	goTestName   = regexp.MustCompile(`^Test(?:[^a-z]\w*)?$`)
	hunkHeader   = regexp.MustCompile(`^@@ -\S+ \+(\d+)(?:,(\d+))? @@`)
	rustFunction = regexp.MustCompile(`^(?:async )?fn (\w+)`)
)

type lineRange struct {
	first, last int
	deletion    bool
}

func changedCommand(args []string) int {
	flags := flag.NewFlagSet("changed", flag.ContinueOnError)
	mainRef := flags.String("main", "origin/main", "")
	headRef := flags.String("head", "HEAD", "")
	if err := flags.Parse(args); err != nil || flags.NArg() != 0 {
		fmt.Fprint(os.Stderr, usage)
		return 2
	}
	root, err := git("rev-parse", "--show-toplevel")
	if err != nil {
		return fail(err)
	}
	if err := os.Chdir(root); err != nil {
		return fail(err)
	}
	head, err := git("rev-parse", *headRef)
	if err != nil {
		return fail(fmt.Errorf("git rev-parse %s: %v", *headRef, err))
	}
	base, err := git("merge-base", *mainRef, head)
	if err != nil {
		return fail(fmt.Errorf("no merge base with %s: %v", *mainRef, err))
	}
	units, err := changedTestUnits(base, head)
	if err != nil {
		return fail(err)
	}
	for _, unit := range units {
		fmt.Println(unit)
	}
	return 0
}

func gitOutput(args ...string) ([]byte, error) {
	out, err := exec.Command("git", args...).Output()
	var exitErr *exec.ExitError
	if errors.As(err, &exitErr) {
		return out, fmt.Errorf("git %s: %s", strings.Join(args, " "), strings.TrimSpace(string(exitErr.Stderr)))
	}
	return out, err
}

func changedTestUnits(base, head string) ([]string, error) {
	hunks, err := gitOutput("diff", "-U0", "--no-renames", "--dst-prefix=b/", "--diff-filter=d", base, head, "--", "*_test.go", testWorldTests)
	if err != nil {
		return nil, err
	}
	tests := map[string]bool{}
	for path, ranges := range changedLines(hunks) {
		inTestWorld := strings.HasPrefix(path, testWorldTests)
		if !inTestWorld && !goTestFile(path) {
			continue
		}
		source, err := gitOutput("show", head+":"+path)
		if err != nil {
			return nil, err
		}
		if inTestWorld {
			for _, test := range testWorldTestsIn(path, string(source)) {
				if touches(ranges, test.first, test.last) {
					tests[test.unit] = true
				}
			}
			continue
		}
		ok, err := buildsHere(path, source)
		if err != nil {
			return nil, err
		}
		if !ok {
			continue
		}
		for _, name := range testsTouching(path, source, ranges) {
			tests[goUnit(path, name)] = true
		}
	}
	list := make([]string, 0, len(tests))
	for unit := range tests {
		list = append(list, unit)
	}
	sort.Strings(list)
	return list, nil
}

func isGoTest(name string) bool {
	return goTestName.MatchString(name) && name != "TestMain"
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

func buildsHere(file string, source []byte) (bool, error) {
	context := build.Default
	context.OpenFile = func(string) (io.ReadCloser, error) {
		return io.NopCloser(bytes.NewReader(source)), nil
	}
	return context.MatchFile(filepath.Dir(file), filepath.Base(file))
}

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
		if count == 0 {
			ranges[path] = append(ranges[path], lineRange{first: first, last: first, deletion: true})
		} else {
			ranges[path] = append(ranges[path], lineRange{first: first, last: first + count - 1})
		}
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
	return slices.ContainsFunc(ranges, func(changed lineRange) bool {
		if changed.deletion {
			return changed.first >= first && changed.first < last
		}
		return changed.first <= last && changed.last >= first
	})
}

type testWorldTest struct {
	unit        string
	first, last int
}

func testWorldTestsIn(repoPath, source string) []testWorldTest {
	module, ok := strings.CutPrefix(repoPath, testWorldTests)
	if ok {
		module, ok = strings.CutSuffix(module, ".rs")
	}
	if !ok {
		return nil
	}
	prefix := strings.ReplaceAll(module, "/", "::") + "::"
	if module == "main" {
		prefix = ""
	}
	var tests []testWorldTest
	first, open := 0, false
	for i, line := range strings.Split(source, "\n") {
		line = strings.TrimSuffix(line, "\r")
		switch match := rustFunction.FindStringSubmatch(line); {
		case line == "#[test]":
			first = i + 1
		case first > 0 && match != nil:
			tests = append(tests, testWorldTest{unit: testhistory.TestWorldTarget + " " + prefix + match[1], first: first, last: i + 1})
			first, open = 0, !strings.HasSuffix(line, "}")
		case open && line == "}":
			tests[len(tests)-1].last = i + 1
			open = false
		}
	}
	return tests
}
