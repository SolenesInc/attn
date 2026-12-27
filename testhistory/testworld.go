package testhistory

import (
	"regexp"
	"strings"
)

const (
	testWorldCrate = "attn-testworld"
	// TestWorldTarget holds the tests of the Rust daemon that need its built programs. Each test in it is a unit of its
	// own, as a Go test is.
	TestWorldTarget = "cargo " + testWorldCrate + " --test wire"
	// TestWorldTests is the folder of the files that TestWorldTarget compiles.
	TestWorldTests = "rust/" + testWorldCrate + "/tests/wire/"
)

type TestWorldTest struct {
	Unit        string
	First, Last int
}

var rustFunction = regexp.MustCompile(`^(?:async )?fn (\w+)`)

// TestWorldTestsIn finds the tests of a file of TestWorldTests, which rustfmt keeps in one layout.
func TestWorldTestsIn(repoPath, source string) []TestWorldTest {
	module, ok := strings.CutPrefix(repoPath, TestWorldTests)
	if ok {
		module, ok = strings.CutSuffix(module, ".rs")
	}
	if !ok {
		return nil
	}
	path := strings.ReplaceAll(module, "/", "::") + "::"
	if module == "main" {
		path = ""
	}
	var tests []TestWorldTest
	first, open := 0, false
	for i, line := range strings.Split(source, "\n") {
		switch match := rustFunction.FindStringSubmatch(line); {
		case line == "#[test]":
			first = i + 1
		case first > 0 && match != nil:
			tests = append(tests, TestWorldTest{Unit: TestWorldTarget + " " + path + match[1], First: first, Last: i + 1})
			first, open = 0, !strings.HasSuffix(line, "}")
		case open && line == "}":
			tests[len(tests)-1].Last = i + 1
			open = false
		}
	}
	return tests
}

func isTestWorldTest(unit string) bool {
	return strings.HasPrefix(unit, TestWorldTarget+" ")
}
