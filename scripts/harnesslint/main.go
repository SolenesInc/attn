package main

import (
	"bufio"
	"flag"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"

	"github.com/victorarias/attn/internal/harness/builtinfacts"
)

const (
	listFile  = "scripts/harnesslint/violations.txt"
	allowFile = "scripts/harnesslint/allow.txt"
)

var builtinHarnessIDs = func() []string {
	ids := builtinfacts.IDs()
	out := make([]string, len(ids))
	for i, id := range ids {
		out[i] = string(id)
	}
	return out
}()

var appRoots = []string{"pty-host", "native", "cli", "mobile", "rust"}

var appSkippedDirs = map[string]bool{"node_modules": true, "target": true, "dist": true, "build": true, ".git": true, "Pods": true, "DerivedData": true}

var appExtensions = map[string]bool{".rs": true, ".ts": true, ".tsx": true, ".js": true, ".mjs": true, ".swift": true}

var appHarnessLiteral = regexp.MustCompile("[\"'](" + strings.Join(builtinHarnessIDs, "|") + ")[\"']")

var inlineModule = regexp.MustCompile(`^(pub(\([^)]*\))? )?mod \w+ \{`)

type finding struct{ path, what string }

func (f finding) key() string { return f.path + "\t" + f.what }

func (f finding) String() string { return f.path + ": " + f.what }

func main() {
	list := flag.Bool("list", false, "print every finding outside the allow-list, listed or not")
	update := flag.Bool("update", false, "remove the listed violations that are gone; never adds one")
	flag.Parse()
	if err := run(*list, *update); err != nil {
		fmt.Fprintln(os.Stderr, "harnesslint:", err)
		os.Exit(1)
	}
}

func run(list, update bool) error {
	if _, err := os.Stat(listFile); err != nil {
		return fmt.Errorf("%w; run from the repository root", err)
	}
	allowed, err := readAllowList()
	if err != nil {
		return err
	}
	findings, err := appFindings()
	if err != nil {
		return err
	}
	var kept []finding
	used := map[allowEntry]bool{}
	for _, f := range findings {
		if entry, ok := allowed.match(f); ok {
			used[entry] = true
			continue
		}
		kept = append(kept, f)
	}
	sort.Slice(kept, func(i, j int) bool { return kept[i].key() < kept[j].key() })
	if list {
		for _, f := range kept {
			fmt.Println(f.key())
		}
		return nil
	}
	listed, err := readLines(listFile)
	if err != nil {
		return err
	}
	remaining := map[string]int{}
	for _, key := range listed {
		remaining[key]++
	}
	var added []finding
	for _, f := range kept {
		if remaining[f.key()] > 0 {
			remaining[f.key()]--
			continue
		}
		added = append(added, f)
	}
	var gone []string
	for _, key := range listed {
		if remaining[key] > 0 {
			gone = append(gone, key)
			remaining[key]--
		}
	}
	var staleAllow []string
	for _, entry := range allowed {
		if !used[entry] {
			staleAllow = append(staleAllow, string(entry))
		}
	}
	if update {
		return shortenList(listed, gone)
	}
	var problems []string
	if len(added) > 0 {
		lines := make([]string, len(added))
		for i, f := range added {
			lines[i] = "  " + f.String()
		}
		problems = append(problems, "generic code names a built-in harness:\n"+strings.Join(lines, "\n")+
			"\nAsk the harness instead: its facts are in the harness catalog that the daemon pushes. "+
			"If this code was already listed and was only moved or renamed, rename its line in "+listFile+" in the same landing, so the count stays the same. "+
			"A string that only looks like a harness id goes in "+allowFile+" with its reason; ask your reviewer before adding one.")
	}
	if len(gone) > 0 {
		problems = append(problems, fmt.Sprintf("%d listed violations are gone; run `go run ./scripts/harnesslint -update` to shorten %s:\n  %s",
			len(gone), listFile, strings.Join(gone, "\n  ")))
	}
	if len(staleAllow) > 0 {
		problems = append(problems, "these "+allowFile+" entries match nothing; remove them:\n  "+strings.Join(staleAllow, "\n  "))
	}
	programs, err := programsWrittenInRust()
	if err != nil {
		return err
	}
	if len(programs) > 0 {
		problems = append(problems, "a program that Rust code writes itself can fail to run with \"text file busy\", because a process that another test starts meanwhile holds it open:\n  "+
			strings.Join(programs, "\n  ")+"\nWrite it with attn_test_programs::write_program.")
	}
	if len(problems) > 0 {
		return fmt.Errorf("%s", strings.Join(problems, "\n\n"))
	}
	fmt.Printf("harnesslint: %d listed violations remain in %s\n", len(listed), listFile)
	return nil
}

func shortenList(listed, gone []string) error {
	drop := map[string]int{}
	for _, key := range gone {
		drop[key]++
	}
	var keep []string
	for _, key := range listed {
		if drop[key] > 0 {
			drop[key]--
			continue
		}
		keep = append(keep, key)
	}
	content := strings.Join(keep, "\n")
	if content != "" {
		content += "\n"
	}
	fmt.Printf("harnesslint: removed %d gone violations; %d remain\n", len(gone), len(keep))
	return os.WriteFile(listFile, []byte(content), 0o644)
}

type allowEntry string

type allowList []allowEntry

func (a allowList) match(f finding) (allowEntry, bool) {
	for _, entry := range a {
		path := string(entry)
		if path == f.path || strings.HasSuffix(path, "/") && strings.HasPrefix(f.path, path) {
			return entry, true
		}
	}
	return "", false
}

func readAllowList() (allowList, error) {
	lines, err := readLines(allowFile)
	if err != nil {
		return nil, err
	}
	var list allowList
	for i, line := range lines {
		if strings.HasPrefix(line, "#") {
			continue
		}
		fields := strings.Fields(line)
		if len(fields) < 2 {
			return nil, fmt.Errorf("%s:%d: want \"<file or directory/> <reason>\", got %q", allowFile, i+1, line)
		}
		list = append(list, allowEntry(fields[0]))
	}
	return list, nil
}

func readLines(path string) ([]string, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var lines []string
	for _, line := range strings.Split(string(data), "\n") {
		if strings.TrimSpace(line) != "" {
			lines = append(lines, line)
		}
	}
	return lines, nil
}

func appFindings() ([]finding, error) {
	var found []finding
	for _, root := range appRoots {
		err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if entry.IsDir() {
				if appSkippedDirs[entry.Name()] {
					return filepath.SkipDir
				}
				return nil
			}
			if !appExtensions[filepath.Ext(path)] || isAppTestFile(path) {
				return nil
			}
			fileFound, err := appFileFindings(path)
			found = append(found, fileFound...)
			return err
		})
		if err != nil {
			return nil, err
		}
	}
	return found, nil
}

func isAppTestFile(path string) bool {
	base := filepath.Base(path)
	return strings.Contains(path, "/tests/") || strings.Contains(path, "/__tests__/") ||
		strings.HasSuffix(base, "_test.rs") || strings.HasSuffix(base, "_tests.rs") || base == "tests.rs" ||
		strings.Contains(base, ".test.") || strings.Contains(base, ".spec.")
}

func appFileFindings(path string) ([]finding, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	var found []finding
	scanner := bufio.NewScanner(file)
	scanner.Buffer(make([]byte, 1<<20), 64<<20)
	ofTests := false
	for scanner.Scan() {
		line := scanner.Text()
		if ofTests && inlineModule.MatchString(line) {
			break
		}
		ofTests = strings.HasPrefix(line, "#[cfg(test)]") || ofTests && strings.HasPrefix(line, "#[")
		for _, match := range appHarnessLiteral.FindAllStringSubmatch(line, -1) {
			found = append(found, finding{path: path, what: fmt.Sprintf("names %q", match[1])})
		}
	}
	return found, scanner.Err()
}
