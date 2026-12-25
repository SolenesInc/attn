package main

import (
	"bufio"
	"encoding/json"
	"flag"
	"fmt"
	"go/ast"
	"go/build/constraint"
	"go/parser"
	"go/token"
	"maps"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
)

const usage = `usage: go run ./scripts/rust-remaining [-ready] SEED-FOLDER

Lists the Wire and Stack tests of the daemon, and the tests of internal/bridge
and internal/ptybackend, that scripts/rust-target-tests does not name: each with
the feature that owns it and what it still waits for. SEED-FOLDER is the folder
of the seed that plans the conversion. It holds tests.json, which gives each test
file its feature, and remaining-runs.tsv, which holds what a run or a reader
found: a test, "waits", "cannot" or "differs", and why, with tabs between.

What a test waits for is read from its code: the commands, the agents and the
machines that it and its helpers name, beside the unconverted.rs files of
rust/attnd. A test that names none of those looks ready. Only a run tells.

`

var (
	wireDirs   = []string{"internal/daemon", "cmd/attnd"}
	driverDirs = []string{"internal/bridge", "internal/ptybackend"}
	harness    = "internal/testworld"
)

var standIns = map[string]string{
	"watchChatOver": "a chat that a phone watches (phones)", "runCommand": "`ask_command_open` from a phone (phones)",
	"PrepareOutpostPair": "an outpost (machines)", "NewSSH": "an outpost (machines)", "InstallsOnOutposts": "an outpost (machines)",
	"StartNativeApp": "the native app", "AttnUpdateBinary": "an update of attn",
	"StartRelease": "a release build", "AttnBinaryWithSnapshotFormat": "a build with another snapshot format",
}

const ready = "looks ready"

type test struct {
	name, pkg, file, feature string
	waits                    []string
	verdict, why             string
}

type function struct {
	name string
	body *ast.FuncDecl
	file string
}

type source struct {
	byName    map[string][]function
	tests     []function
	realAgent map[string]bool
	inside    map[string]bool
}

func main() {
	onlyReady := flag.Bool("ready", false, "print only the names of the tests that look ready, by feature")
	flag.Usage = func() {
		fmt.Fprint(os.Stderr, usage)
		flag.PrintDefaults()
	}
	flag.Parse()
	if flag.NArg() != 1 {
		flag.Usage()
		os.Exit(2)
	}
	if err := run(flag.Arg(0), *onlyReady); err != nil {
		fmt.Fprintln(os.Stderr, "rust-remaining:", err)
		os.Exit(1)
	}
}

func run(seed string, onlyReady bool) error {
	features, err := readFeatures(filepath.Join(seed, "tests.json"))
	if err != nil {
		return err
	}
	judged, beside, err := readJudged("scripts/rust-target-tests")
	if err != nil {
		return err
	}
	missing, err := readMissing("rust/attnd/src")
	if err != nil {
		return err
	}
	commands, err := readCommands("internal/protocol/constants.go")
	if err != nil {
		return err
	}
	runs, err := readRuns(filepath.Join(seed, "remaining-runs.tsv"))
	if err != nil {
		return err
	}
	world, err := read(harness, nil)
	if err != nil {
		return err
	}
	var remaining []test
	total := 0
	for _, dir := range slices.Concat(wireDirs, driverDirs) {
		read, err := read(dir, func(file string) bool {
			return slices.Contains(driverDirs, dir) || strings.HasSuffix(file, "_wire_test.go") || strings.HasSuffix(file, "_stack_test.go")
		})
		if err != nil {
			return err
		}
		total += len(read.tests)
		for _, found := range read.tests {
			if judged[dir+" "+found.name] {
				continue
			}
			one := test{name: found.name, pkg: dir, file: found.file, feature: features[found.file]}
			switch {
			case one.feature != "":
			case dir == "internal/bridge":
				one.feature = "machines"
			case dir == "internal/ptybackend":
				one.feature = "terminals"
			default:
				one.feature = "no owner"
			}
			one.waits = waits(found, slices.Contains(driverDirs, dir), read, world, commands, missing)
			if known, ok := runs[found.name]; ok {
				one.verdict, one.why = known[0], known[1]
			}
			remaining = append(remaining, one)
		}
	}
	if onlyReady {
		printReady(remaining)
		return nil
	}
	print(remaining, total, len(judged), beside)
	return nil
}

func waits(from function, driver bool, own, world *source, commands, missing map[string]string) []string {
	found := map[string]bool{}
	if own.realAgent[from.file] {
		found["a real agent (build tag)"] = true
	}
	if own.inside[from.file] {
		found["cannot: it calls the Go code itself"] = true
	}
	throughDriver := false
	seen := map[*ast.FuncDecl]bool{}
	var walk func(function)
	name := func(name string) {
		throughDriver = throughDriver || name == "envDriver" || name == "rustDriverEnv"
		if what, ok := standIns[name]; ok {
			found[what] = true
		}
		if command, ok := commands[name]; ok {
			if feature, ok := missing[command]; ok {
				found["`"+command+"` ("+feature+")"] = true
			}
		}
	}
	follow := func(name string) {
		for _, in := range []*source{own, world} {
			if declared := in.byName[name]; len(declared) == 1 {
				walk(declared[0])
				return
			}
		}
	}
	called := func(expression ast.Expr) {
		switch expression := expression.(type) {
		case *ast.Ident:
			follow(expression.Name)
		case *ast.SelectorExpr:
			follow(expression.Sel.Name)
		case *ast.IndexExpr:
			if generic, ok := expression.X.(*ast.Ident); ok {
				follow(generic.Name)
			}
		}
	}
	walk = func(f function) {
		if seen[f.body] {
			return
		}
		seen[f.body] = true
		ast.Inspect(f.body, func(node ast.Node) bool {
			switch node := node.(type) {
			case *ast.Ident:
				name(node.Name)
			case *ast.CallExpr:
				called(node.Fun)
				for _, arg := range node.Args {
					called(arg)
				}
				words := literals(node.Args)
				for of, feature := range missing {
					if strings.Contains(of, " ") && strings.Contains(" "+words+" ", " "+of+" ") {
						found["`attn "+of+"` ("+feature+")"] = true
					}
				}
			}
			return true
		})
	}
	walk(from)
	if driver && !throughDriver {
		return []string{"cannot: it calls the Go code itself"}
	}
	return slices.Sorted(maps.Keys(found))
}

func literals(args []ast.Expr) string {
	var words []string
	for _, arg := range args {
		if text, ok := arg.(*ast.BasicLit); ok && text.Kind == token.STRING {
			if word, err := strconv.Unquote(text.Value); err == nil {
				words = append(words, word)
			}
		}
	}
	return strings.Join(words, " ")
}

func read(dir string, holdsTests func(string) bool) (*source, error) {
	files, err := filepath.Glob(filepath.Join(dir, "*.go"))
	if err != nil {
		return nil, err
	}
	out := &source{byName: map[string][]function{}, realAgent: map[string]bool{}, inside: map[string]bool{}}
	set := token.NewFileSet()
	for _, path := range files {
		if holdsTests != nil && !strings.HasSuffix(path, "_test.go") {
			continue
		}
		parsed, err := parser.ParseFile(set, path, nil, parser.ParseComments)
		if err != nil {
			return nil, err
		}
		out.realAgent[path] = needsTag(parsed, "realclaude")
		out.inside[path] = !strings.HasSuffix(parsed.Name.Name, "_test") && parsed.Name.Name != "main"
		for _, decl := range parsed.Decls {
			declared, ok := decl.(*ast.FuncDecl)
			if !ok {
				continue
			}
			f := function{name: declared.Name.Name, body: declared, file: path}
			if holdsTests != nil && declared.Recv == nil && strings.HasPrefix(f.name, "Test") && f.name != "TestMain" {
				if holdsTests(path) {
					out.tests = append(out.tests, f)
				}
				continue
			}
			out.byName[f.name] = append(out.byName[f.name], f)
		}
	}
	return out, nil
}

func needsTag(file *ast.File, tag string) bool {
	for _, group := range file.Comments {
		if group.Pos() > file.Package {
			break
		}
		for _, comment := range group.List {
			expression, err := constraint.Parse(comment.Text)
			if err == nil && !expression.Eval(func(set string) bool { return set != tag }) {
				return true
			}
		}
	}
	return false
}

func readFeatures(path string) (map[string]string, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var groups map[string][]struct{ File string }
	if err := json.Unmarshal(raw, &groups); err != nil {
		return nil, err
	}
	features := map[string]string{}
	for feature, files := range groups {
		for _, file := range files {
			features[file.File] = feature
		}
	}
	return features, nil
}

func readJudged(path string) (judged map[string]bool, beside int, err error) {
	judged = map[string]bool{}
	err = eachLine(path, func(line string) {
		fields := strings.Fields(line)
		if len(fields) < 2 || strings.HasPrefix(line, "#") {
			return
		}
		judged[strings.TrimPrefix(fields[0], "./")+" "+fields[1]] = true
		if len(fields) == 3 {
			beside++
		}
	})
	return judged, beside, err
}

var (
	quoted  = regexp.MustCompile(`"([a-z][a-z_ -]+)"`)
	field   = regexp.MustCompile(`(?s)\b(app|socket|machine|gateway|catalog): &\[(.*?)\]`)
	command = regexp.MustCompile(`^\s*(Cmd\w+)\s*=\s*"([^"]+)"`)
)

func readMissing(root string) (map[string]string, error) {
	files, err := filepath.Glob(filepath.Join(root, "*", "unconverted.rs"))
	if err != nil {
		return nil, err
	}
	missing := map[string]string{}
	for _, path := range files {
		raw, err := os.ReadFile(path)
		if err != nil {
			return nil, err
		}
		feature := filepath.Base(filepath.Dir(path))
		for _, list := range field.FindAllStringSubmatch(string(raw), -1) {
			for _, item := range quoted.FindAllStringSubmatch(list[2], -1) {
				missing[item[1]] = feature
			}
		}
	}
	return missing, nil
}

func readCommands(path string) (map[string]string, error) {
	commands := map[string]string{}
	return commands, eachLine(path, func(line string) {
		if found := command.FindStringSubmatch(line); found != nil {
			commands[found[1]] = found[2]
		}
	})
}

func readRuns(path string) (map[string][2]string, error) {
	runs := map[string][2]string{}
	err := eachLine(path, func(line string) {
		if fields := strings.SplitN(line, "\t", 3); len(fields) == 3 {
			runs[fields[0]] = [2]string{fields[1], fields[2]}
		}
	})
	if os.IsNotExist(err) {
		return runs, nil
	}
	return runs, err
}

func eachLine(path string, each func(string)) error {
	file, err := os.Open(path)
	if err != nil {
		return err
	}
	defer file.Close()
	lines := bufio.NewScanner(file)
	for lines.Scan() {
		each(lines.Text())
	}
	return lines.Err()
}

func (t test) reason() string {
	switch {
	case t.verdict != "":
		return t.verdict + ": " + t.why
	case len(t.waits) == 0:
		return ready
	default:
		return strings.Join(t.waits, ", ")
	}
}

func byFeature(remaining []test) map[string][]test {
	features := map[string][]test{}
	for _, one := range remaining {
		features[one.feature] = append(features[one.feature], one)
	}
	return features
}

func printReady(remaining []test) {
	features := byFeature(remaining)
	for _, feature := range slices.Sorted(maps.Keys(features)) {
		for _, one := range features[feature] {
			if one.reason() == ready {
				fmt.Printf("%s\t./%s\t%s\n", feature, one.pkg, one.name)
			}
		}
	}
}

func print(remaining []test, total, judged, beside int) {
	features := byFeature(remaining)
	fmt.Printf("# Tests of the daemon that do not judge the Rust daemon yet\n\n")
	fmt.Printf("%d of %d tests are not in `scripts/rust-target-tests`, which names %d. %d of those it names still run beside a Go daemon.\n\n", len(remaining), total, judged, beside)
	fmt.Println("Made by `go run ./scripts/rust-remaining SEED-FOLDER`. What a test waits for is read from its code, except where the line starts with waits, cannot or differs: that comes from a run or a reader, in `remaining-runs.tsv`. \"looks ready\" means that its code names nothing that is missing; only a run tells.")
	fmt.Printf("\n| Feature | Remaining | Look ready | Known from a run |\n|---|--:|--:|--:|\n")
	for _, feature := range slices.Sorted(maps.Keys(features)) {
		looksReady, known := 0, 0
		for _, one := range features[feature] {
			if one.verdict != "" {
				known++
			} else if len(one.waits) == 0 {
				looksReady++
			}
		}
		fmt.Printf("| %s | %d | %d | %d |\n", feature, len(features[feature]), looksReady, known)
	}
	for _, feature := range slices.Sorted(maps.Keys(features)) {
		fmt.Printf("\n## %s\n", feature)
		reasons := map[string][]test{}
		for _, one := range features[feature] {
			reasons[one.reason()] = append(reasons[one.reason()], one)
		}
		for _, reason := range slices.Sorted(maps.Keys(reasons)) {
			fmt.Printf("\n%s (%d)\n\n", reason, len(reasons[reason]))
			for _, one := range reasons[reason] {
				fmt.Printf("- %s `%s`\n", one.name, one.file)
			}
		}
	}
}
