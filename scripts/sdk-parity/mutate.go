package main

import (
	"errors"
	"flag"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"regexp"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
	"golang.org/x/tools/go/ast/astutil"
)

// replayJudge is the in-force replay that judges a mutant and measures the contract core's branches
// (docs/internal/sdk-parity.md, "Mutants and unreached branches").
const replayJudge = "^(TestInForceScenariosReplayOnTheKernel|TestInForceScenariosReplayInProcess|TestSweepCasesSpawnLikeTheSDK)$"

var replayPackages = []string{"./internal/claudesdk", "./internal/claudesdk/query"}

// prototypeMutants are the three differences only the harness found in the prototype stand-in (plot finding F5).
var prototypeMutants = []string{
	"drop-env capture.env:CLAUDE_CODE_SDK_READS_SESSION_STATE",
	"drop-field systemPrompt initializeTable",
	"drop-field toolUseID CanUseToolRequest.Response",
}

var mutationOperators = []string{"drop-env", "drop-argv", "swap-argv", "drop-field", "scale-constant"}

type mutant struct {
	Name     string
	Operator string
	Families []string
	File     string
	Source   []byte
}

type mutantResult struct {
	mutant
	Killed bool
	By     string
	Broken string
}

type branch struct {
	Key      string
	Families []string
}

type gapNote struct {
	Kind string
	Text string
}

func mutateCommand(args []string) error {
	flags := flag.NewFlagSet("mutate", flag.ContinueOnError)
	outDir := flags.String("out", "", "write mutate.txt and the coverage profile under this folder")
	branchesOnly := flags.Bool("branches", false, "only check that every unreached branch has a note, without running mutants")
	if err := flags.Parse(args); err != nil {
		return err
	}
	root := repoRoot()
	dir := *outDir
	if dir == "" {
		dir = filepath.Join(runsDir(), "mutate-"+time.Now().Format("20060102-150405"))
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	core := filepath.Join(root, "internal", "claudesdk")
	families, err := portFamilies(filepath.Join(core, "families.txt"))
	if err != nil {
		return err
	}
	mutants, err := generateMutants(core, families)
	if err != nil {
		return err
	}
	notesPath := filepath.Join(corpusDir(), "gaps.txt")
	notes, err := readGapNotes(notesPath)
	if err != nil {
		return err
	}
	reportPath := filepath.Join(dir, "mutate.txt")
	report, err := os.Create(reportPath)
	if err != nil {
		return err
	}
	defer report.Close()
	w := io.MultiWriter(os.Stdout, report)

	profile := filepath.Join(dir, "cover.out")
	fmt.Fprintf(w, "== judge: go test -run '%s' %s\n", replayJudge, strings.Join(replayPackages, " "))
	start := time.Now()
	if out, err := replayTest(root, "-coverpkg=./internal/claudesdk", "-coverprofile="+profile); err != nil {
		fmt.Fprintf(w, "%s== baseline: FAILED: %v\n", out, err)
		return fmt.Errorf("the replay fails with no mutant; see %s", reportPath)
	}
	fmt.Fprintf(w, "== baseline: passed with branch coverage in %s\n", time.Since(start).Round(time.Second))
	blocks, branches, err := unreachedBranches(core, profile, families)
	if err != nil {
		return err
	}

	if *branchesOnly {
		branchNotes := map[string]gapNote{}
		for key, note := range notes {
			if strings.HasPrefix(key, "branch ") {
				branchNotes[key] = note
			}
		}
		problems := writeBranchReport(w, blocks, branches, branchNotes)
		writeStaleNotes(w, branchNotes, nil, branches)
		return reportProblems(w, problems, reportPath, notesPath)
	}

	workers := max(1, runtime.NumCPU()/4)
	fmt.Fprintf(w, "== mutants: %d, %d at a time\n", len(mutants), workers)
	start = time.Now()
	results, err := runMutants(root, filepath.Join(dir, "mutants"), mutants, workers)
	if err != nil {
		return err
	}
	fmt.Fprintf(w, "== mutants took %s\n", time.Since(start).Round(time.Second))

	problems := writeMutantReport(w, results, notes)
	problems = append(problems, writeBranchReport(w, blocks, branches, notes)...)
	writeStaleNotes(w, notes, results, branches)
	writeRequests(w, results, branches, notes)
	return reportProblems(w, problems, reportPath, notesPath)
}

func reportProblems(w io.Writer, problems []string, reportPath, notesPath string) error {
	fmt.Fprintf(w, "== report: %s\n", reportPath)
	if len(problems) > 0 {
		fmt.Fprintln(w, "== problems")
		for _, p := range problems {
			fmt.Fprintln(w, p)
		}
		return fmt.Errorf("mutate: %d problems; see %s and the notes in %s", len(problems), reportPath, notesPath)
	}
	return nil
}

func replayTest(root string, extra ...string) (string, error) {
	args := append([]string{"test", "-vet=off", "-failfast", "-run", replayJudge}, extra...)
	cmd := exec.Command("go", append(args, replayPackages...)...)
	cmd.Dir = root
	out, err := cmd.CombinedOutput()
	return string(out), err
}

var (
	failedTest    = regexp.MustCompile(`(?m)^\s*--- FAIL: (\S+)`)
	failedPackage = regexp.MustCompile(`(?m)^FAIL\t(\S+)`)
	buildFailed   = regexp.MustCompile(`\[(build|setup) failed\]`)
)

func runMutants(root, dir string, mutants []mutant, workers int) ([]mutantResult, error) {
	results := make([]mutantResult, len(mutants))
	errs := make([]error, len(mutants))
	next := make(chan int)
	var wg sync.WaitGroup
	for range workers {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for i := range next {
				results[i], errs[i] = runMutant(root, filepath.Join(dir, strconv.Itoa(i)), mutants[i])
			}
		}()
	}
	for i := range mutants {
		next <- i
	}
	close(next)
	wg.Wait()
	return results, errors.Join(errs...)
}

func runMutant(root, dir string, m mutant) (mutantResult, error) {
	r := mutantResult{mutant: m}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return r, err
	}
	mutated := filepath.Join(dir, filepath.Base(m.File))
	if err := os.WriteFile(mutated, m.Source, 0o644); err != nil {
		return r, err
	}
	overlay := filepath.Join(dir, "overlay.json")
	if err := writeJSON(overlay, map[string]map[string]string{"Replace": {m.File: mutated}}); err != nil {
		return r, err
	}
	out, err := replayTest(root, "-overlay="+overlay)
	if err == nil {
		return r, nil
	}
	var exit *exec.ExitError
	if !errors.As(err, &exit) {
		return r, fmt.Errorf("mutant %s: %w", m.Name, err)
	}
	if buildFailed.MatchString(out) {
		r.Broken = firstLines(out, 5)
		return r, nil
	}
	r.Killed = true
	r.By = "a failure"
	if tests := failedTest.FindAllStringSubmatch(out, -1); len(tests) > 0 {
		r.By = tests[0][1]
		for _, t := range tests {
			if strings.HasPrefix(t[1], tests[0][1]+"/") {
				r.By = t[1]
				break
			}
		}
	} else if pkg := failedPackage.FindStringSubmatch(out); pkg != nil {
		r.By = "a panic or timeout in " + pkg[1]
	}
	return r, nil
}

func firstLines(s string, n int) string {
	lines := strings.Split(strings.TrimSpace(s), "\n")
	return strings.Join(lines[:min(n, len(lines))], " | ")
}

func writeMutantReport(w io.Writer, results []mutantResult, notes map[string]gapNote) []string {
	var problems []string
	fmt.Fprintln(w, "== prototype mutants")
	for _, name := range prototypeMutants {
		i := slices.IndexFunc(results, func(r mutantResult) bool { return r.Name == name })
		switch {
		case i < 0:
			fmt.Fprintf(w, "missing  %s\n", name)
			problems = append(problems, "prototype mutant "+name+" is not generated")
		case results[i].Killed:
			fmt.Fprintf(w, "killed   %s  by %s\n", name, results[i].By)
		default:
			fmt.Fprintf(w, "SURVIVED %s\n", name)
			problems = append(problems, "prototype mutant "+name+" survived")
		}
	}
	fmt.Fprintln(w, "== operators")
	for _, op := range mutationOperators {
		var killed, survived, broken int
		for _, r := range results {
			switch {
			case r.Operator != op:
			case r.Broken != "":
				broken++
			case r.Killed:
				killed++
			default:
				survived++
			}
		}
		fmt.Fprintf(w, "%-15s %3d mutants  %3d killed  %3d survived", op, killed+survived+broken, killed, survived)
		if broken > 0 {
			fmt.Fprintf(w, "  %d did not compile", broken)
		}
		fmt.Fprintln(w)
	}
	fmt.Fprintln(w, "== survivors")
	for _, r := range results {
		if r.Killed || r.Broken != "" {
			continue
		}
		note, ok := notes["mutant "+r.Name]
		fmt.Fprintf(w, "%s  [%s]\n    %s\n", r.Name, strings.Join(r.Families, ", "), describeNote(note, ok))
		if !ok {
			problems = append(problems, "mutant "+r.Name+" survived and has no note")
		}
	}
	fmt.Fprintln(w, "== did not compile")
	for _, r := range results {
		if r.Broken != "" {
			fmt.Fprintf(w, "%s: %s\n", r.Name, r.Broken)
			problems = append(problems, "mutant "+r.Name+" did not compile")
		}
	}
	fmt.Fprintln(w, "== killed")
	for _, r := range results {
		if r.Killed {
			fmt.Fprintf(w, "%s  by %s\n", r.Name, r.By)
		}
	}
	return problems
}

func writeBranchReport(w io.Writer, blocks int, branches []branch, notes map[string]gapNote) []string {
	var problems []string
	fmt.Fprintf(w, "== branches: %d of internal/claudesdk's %d blocks unreached\n", len(branches), blocks)
	for _, b := range branches {
		note, ok := notes["branch "+b.Key]
		fmt.Fprintf(w, "%s  [%s]\n    %s\n", b.Key, strings.Join(b.Families, ", "), describeNote(note, ok))
		if !ok {
			problems = append(problems, "branch "+b.Key+" is unreached and has no note")
		}
	}
	return problems
}

func describeNote(n gapNote, ok bool) string {
	if !ok {
		return "NO NOTE: add a scenario request or a reason to internal/sdkparity/corpus/gaps.txt"
	}
	return n.Kind + ": " + n.Text
}

func writeStaleNotes(w io.Writer, notes map[string]gapNote, results []mutantResult, branches []branch) {
	live := map[string]bool{}
	for _, r := range results {
		if !r.Killed && r.Broken == "" {
			live["mutant "+r.Name] = true
		}
	}
	for _, b := range branches {
		live["branch "+b.Key] = true
	}
	var stale []string
	for key := range notes {
		if !live[key] {
			stale = append(stale, key)
		}
	}
	slices.Sort(stale)
	fmt.Fprintf(w, "== stale notes: %d name no survivor or unreached branch; delete them from internal/sdkparity/corpus/gaps.txt\n", len(stale))
	for _, key := range stale {
		fmt.Fprintln(w, key)
	}
}

func writeRequests(w io.Writer, results []mutantResult, branches []branch, notes map[string]gapNote) {
	byFamily := map[string][]string{}
	add := func(key string, families []string) {
		if n, ok := notes[key]; ok && n.Kind == "request" {
			byFamily[families[0]] = append(byFamily[families[0]], key+": "+n.Text)
		}
	}
	for _, r := range results {
		if !r.Killed && r.Broken == "" {
			add("mutant "+r.Name, r.Families)
		}
	}
	for _, b := range branches {
		add("branch "+b.Key, b.Families)
	}
	fmt.Fprintln(w, "== scenario requests by family")
	for _, f := range sdkparity.Families {
		for _, req := range byFamily[f] {
			fmt.Fprintf(w, "%s: %s\n", f, req)
		}
	}
}

// readGapNotes reads gaps.txt: a header line "mutant <name>" or "branch <key>", then one indented line
// "request: <the scenario that would reach it>" or "reason: <why no scenario can>".
func readGapNotes(path string) (map[string]gapNote, error) {
	lines, err := readLines(path)
	if err != nil {
		return nil, err
	}
	notes := map[string]gapNote{}
	key := ""
	for i, line := range lines {
		where := fmt.Sprintf("%s:%d", path, i+1)
		switch {
		case strings.TrimSpace(line) == "" || strings.HasPrefix(line, "#"):
		case strings.HasPrefix(line, "mutant ") || strings.HasPrefix(line, "branch "):
			if key != "" {
				return nil, fmt.Errorf("%s: %s has no note", where, key)
			}
			if _, dup := notes[line]; dup {
				return nil, fmt.Errorf("%s: %s is noted twice", where, line)
			}
			key = line
		case strings.HasPrefix(line, "\t") && key != "":
			kind, text, ok := strings.Cut(strings.TrimSpace(line), ": ")
			if !ok || (kind != "request" && kind != "reason") || text == "" {
				return nil, fmt.Errorf("%s: a note is \"request: <scenario>\" or \"reason: <why>\"", where)
			}
			notes[key] = gapNote{Kind: kind, Text: text}
			key = ""
		default:
			return nil, fmt.Errorf("%s: want \"mutant <name>\", \"branch <key>\" or a tab-indented note", where)
		}
	}
	if key != "" {
		return nil, fmt.Errorf("%s: %s has no note", path, key)
	}
	return notes, nil
}

func portFamilies(path string) (map[string]string, error) {
	lines, err := readLines(path)
	if err != nil {
		return nil, err
	}
	families := map[string]string{}
	for _, line := range lines {
		file, family, ok := strings.Cut(line, " ")
		if ok && filepath.Dir(file) == "internal/claudesdk" {
			families[filepath.Base(file)] = family
		}
	}
	return families, nil
}

// unreachedBranches reads a cover profile of internal/claudesdk and names each block no test reached by its file,
// its function and its first line of code, numbered when a function holds two alike.
func unreachedBranches(core, profile string, families map[string]string) (int, []branch, error) {
	lines, err := readLines(profile)
	if err != nil {
		return 0, nil, err
	}
	counts := map[string]int{}
	var order []string
	for _, line := range lines {
		f := strings.Fields(line)
		if len(f) != 3 || !strings.Contains(f[0], "/internal/claudesdk/") {
			continue
		}
		n, err := strconv.Atoi(f[2])
		if err != nil {
			return 0, nil, fmt.Errorf("%s: %q", profile, line)
		}
		if _, seen := counts[f[0]]; !seen {
			order = append(order, f[0])
		}
		counts[f[0]] += n
	}
	sources := map[string]*sourceFile{}
	seen := map[string]int{}
	var branches []branch
	for _, block := range order {
		if counts[block] > 0 {
			continue
		}
		path, pos, _ := strings.Cut(block, ":")
		name := filepath.Base(path)
		src, ok := sources[name]
		if !ok {
			if src, err = readSourceFile(filepath.Join(core, name)); err != nil {
				return 0, nil, err
			}
			sources[name] = src
		}
		line, col, err := blockStart(pos)
		if err != nil {
			return 0, nil, fmt.Errorf("%s: %w", block, err)
		}
		key := name + " " + src.funcAt(line, col) + ": " + src.codeFrom(line, col)
		seen[key]++
		if n := seen[key]; n > 1 {
			key += " #" + strconv.Itoa(n)
		}
		branches = append(branches, branch{Key: key, Families: []string{families[name]}})
	}
	return len(order), branches, nil
}

func blockStart(pos string) (line, col int, err error) {
	start, _, _ := strings.Cut(pos, ",")
	l, c, _ := strings.Cut(start, ".")
	if line, err = strconv.Atoi(l); err != nil {
		return 0, 0, err
	}
	col, err = strconv.Atoi(c)
	return line, col, err
}

type sourceFile struct {
	fset  *token.FileSet
	file  *ast.File
	src   []byte
	lines []string
}

func readSourceFile(path string) (*sourceFile, error) {
	src, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	fset := token.NewFileSet()
	f, err := parser.ParseFile(fset, path, src, parser.SkipObjectResolution)
	if err != nil {
		return nil, err
	}
	return &sourceFile{fset: fset, file: f, src: src, lines: strings.Split(string(src), "\n")}, nil
}

func (s *sourceFile) offset(pos token.Pos) int { return s.fset.Position(pos).Offset }

func (s *sourceFile) text(n ast.Node) string {
	return string(s.src[s.offset(n.Pos()):s.offset(n.End())])
}

func (s *sourceFile) funcAt(line, col int) string {
	pos := s.fset.File(s.file.Pos()).LineStart(line) + token.Pos(col-1)
	for _, d := range s.file.Decls {
		if fn, ok := d.(*ast.FuncDecl); ok && fn.Pos() <= pos && pos < fn.End() {
			return funcName(fn)
		}
	}
	return "package"
}

func (s *sourceFile) codeFrom(line, col int) string {
	text := strings.TrimSpace(s.lines[line-1][col-1:])
	for l := line; (text == "" || text == "{") && l < len(s.lines); l++ {
		text = strings.TrimSpace(s.lines[l])
	}
	return text
}

func funcName(fn *ast.FuncDecl) string {
	if fn.Recv == nil || len(fn.Recv.List) == 0 {
		return fn.Name.Name
	}
	t := fn.Recv.List[0].Type
	if star, ok := t.(*ast.StarExpr); ok {
		t = star.X
	}
	if index, ok := t.(*ast.IndexExpr); ok {
		t = index.X
	}
	if id, ok := t.(*ast.Ident); ok {
		return id.Name + "." + fn.Name.Name
	}
	return fn.Name.Name
}

// generateMutants writes each mutant of the contract core as a whole mutated file: a row dropped from the env table,
// a row dropped from the argv table or two neighbours swapped, a key dropped from a JSON object the core writes (an
// initialize table row, a json field of an outbound request type or of a struct it marshals, a Record field it
// builds), and each duration constant halved and doubled.
func generateMutants(core string, families map[string]string) ([]mutant, error) {
	paths, err := filepath.Glob(filepath.Join(core, "*.go"))
	if err != nil {
		return nil, err
	}
	var files []*sourceFile
	outbound := map[string]bool{}
	for _, path := range paths {
		if strings.HasSuffix(path, "_test.go") {
			continue
		}
		s, err := readSourceFile(path)
		if err != nil {
			return nil, err
		}
		files = append(files, s)
		if strings.HasPrefix(filepath.Base(path), "outbound_") {
			for _, d := range s.file.Decls {
				if fn, ok := d.(*ast.FuncDecl); ok && fn.Recv != nil && fn.Name.Name == "Subtype" {
					outbound[strings.TrimSuffix(funcName(fn), ".Subtype")] = true
				}
			}
		}
	}
	byOperator := map[string][]mutant{}
	names := map[string]int{}
	for _, s := range files {
		path := s.fset.Position(s.file.Pos()).Filename
		family := []string{families[filepath.Base(path)]}
		add := func(op, name string, fams []string, edits ...sourceEdit) {
			names[name]++
			if n := names[name]; n > 1 {
				name += " #" + strconv.Itoa(n)
			}
			byOperator[op] = append(byOperator[op], mutant{Name: name, Operator: op, Families: fams, File: path, Source: s.apply(edits...)})
		}
		for _, d := range s.file.Decls {
			switch d := d.(type) {
			case *ast.GenDecl:
				for _, spec := range d.Specs {
					switch spec := spec.(type) {
					case *ast.ValueSpec:
						s.valueMutants(d.Tok, spec, family, add)
					case *ast.TypeSpec:
						if st, ok := spec.Type.(*ast.StructType); ok && outbound[spec.Name.Name] {
							s.tagMutants(st, spec.Name.Name, family, add)
						}
					}
				}
			case *ast.FuncDecl:
				s.funcMutants(d, family, add)
			}
		}
	}
	var all []mutant
	for _, op := range mutationOperators {
		all = append(all, byOperator[op]...)
	}
	return all, nil
}

type addMutant func(op, name string, families []string, edits ...sourceEdit)

func (s *sourceFile) valueMutants(tok token.Token, spec *ast.ValueSpec, family []string, add addMutant) {
	if len(spec.Names) != 1 || len(spec.Values) != 1 {
		return
	}
	name, value := spec.Names[0].Name, spec.Values[0]
	if tok == token.CONST && strings.Contains(s.text(value), "time.") {
		add("scale-constant", "scale-constant "+name+" x2", family, s.replace(value, "("+s.text(value)+") * 2"))
		add("scale-constant", "scale-constant "+name+" /2", family, s.replace(value, "("+s.text(value)+") / 2"))
		return
	}
	table, ok := value.(*ast.CompositeLit)
	if tok != token.VAR || !ok {
		return
	}
	rows := make([][]string, len(table.Elts))
	for i, elt := range table.Elts {
		rows[i] = stringLiterals(elt)
		if len(rows[i]) < 2 {
			return
		}
	}
	rowFamily := func(i int) []string { return rows[i][len(rows[i])-1:] }
	for i, elt := range table.Elts {
		switch name {
		case "envTable":
			add("drop-env", "drop-env "+rows[i][0], rowFamily(i), s.dropElement(elt))
		case "argvTable":
			add("drop-argv", "drop-argv "+rows[i][0], rowFamily(i), s.dropElement(elt))
			if i+1 < len(table.Elts) {
				next := table.Elts[i+1]
				fams := slices.Compact(append(slices.Clone(rowFamily(i)), rowFamily(i+1)...))
				add("swap-argv", "swap-argv "+rows[i][0]+" "+rows[i+1][0], fams, s.replace(elt, s.text(next)), s.replace(next, s.text(elt)))
			}
		case "initializeTable":
			add("drop-field", "drop-field "+memberName(rows[i][0])+" initializeTable", rowFamily(i), s.dropElement(elt))
		}
	}
}

func (s *sourceFile) tagMutants(st *ast.StructType, where string, family []string, add addMutant) {
	for _, f := range st.Fields.List {
		if f.Tag == nil {
			continue
		}
		tag, err := strconv.Unquote(f.Tag.Value)
		if err != nil {
			continue
		}
		key, _, _ := strings.Cut(reflect.StructTag(tag).Get("json"), ",")
		if key == "-" {
			continue
		}
		if key == "" && len(f.Names) == 1 {
			key = f.Names[0].Name
		}
		if key == "" {
			continue
		}
		add("drop-field", "drop-field "+key+" "+where, family, s.replace(f.Tag, "`json:\"-\"`"))
	}
}

func (s *sourceFile) funcMutants(fn *ast.FuncDecl, family []string, add addMutant) {
	where := funcName(fn)
	ast.Inspect(fn, func(n ast.Node) bool {
		switch n := n.(type) {
		case *ast.CompositeLit:
			if !isGeneric(n.Type, "Record") {
				return true
			}
			for _, elt := range n.Elts {
				if key := recordKey(elt); key != "" {
					add("drop-field", "drop-field "+key+" "+where, family, s.dropElement(elt), s.keepUsed(elt))
				}
			}
		case *ast.CallExpr:
			if id, ok := n.Fun.(*ast.Ident); ok && id.Name == "append" {
				for i, arg := range n.Args[1:] {
					lit, ok := arg.(*ast.CompositeLit)
					if !ok || !isGeneric(lit.Type, "Field") {
						continue
					}
					key := recordKey(lit)
					if key == "" {
						continue
					}
					drop := sourceEdit{s.offset(n.Args[i].End()), s.offset(arg.End()), ""}
					if len(n.Args) == 2 {
						drop = s.replace(n, s.text(n.Args[0]))
					}
					add("drop-field", "drop-field "+key+" "+where, family, drop, s.keepUsed(lit))
				}
			}
			if sel, ok := n.Fun.(*ast.SelectorExpr); ok && sel.Sel.Name == "Marshal" && len(n.Args) == 1 {
				if pkg, ok := sel.X.(*ast.Ident); ok && pkg.Name == "json" {
					if lit, ok := n.Args[0].(*ast.CompositeLit); ok {
						if st, ok := lit.Type.(*ast.StructType); ok {
							s.tagMutants(st, where, family, add)
						}
					}
				}
			}
		}
		return true
	})
}

func isGeneric(t ast.Expr, name string) bool {
	index, ok := t.(*ast.IndexExpr)
	if !ok {
		return false
	}
	id, ok := index.X.(*ast.Ident)
	return ok && id.Name == name
}

// keepUsed keeps a variable that only a dropped field's value used in use, so the mutant still compiles.
func (s *sourceFile) keepUsed(field ast.Expr) sourceEdit {
	lit := field.(*ast.CompositeLit)
	for _, elt := range lit.Elts {
		kv, ok := elt.(*ast.KeyValueExpr)
		if !ok {
			continue
		}
		key, ok := kv.Key.(*ast.Ident)
		value, isIdent := kv.Value.(*ast.Ident)
		if !ok || key.Name != "Value" || !isIdent || value.Name == "nil" {
			continue
		}
		path, _ := astutil.PathEnclosingInterval(s.file, lit.Pos(), lit.End())
		for i, n := range path[:len(path)-1] {
			if _, ok := path[i+1].(*ast.BlockStmt); ok {
				at := s.offset(n.Pos())
				return sourceEdit{at, at, "_ = " + value.Name + "; "}
			}
		}
	}
	return sourceEdit{}
}

func recordKey(e ast.Expr) string {
	lit, ok := e.(*ast.CompositeLit)
	if !ok {
		return ""
	}
	for _, elt := range lit.Elts {
		kv, ok := elt.(*ast.KeyValueExpr)
		if !ok {
			continue
		}
		if id, ok := kv.Key.(*ast.Ident); ok && id.Name == "Key" {
			if v, ok := kv.Value.(*ast.BasicLit); ok && v.Kind == token.STRING {
				key, err := strconv.Unquote(v.Value)
				if err == nil {
					return key
				}
			}
		}
	}
	return ""
}

func stringLiterals(n ast.Node) []string {
	var out []string
	ast.Inspect(n, func(n ast.Node) bool {
		if lit, ok := n.(*ast.BasicLit); ok && lit.Kind == token.STRING {
			if s, err := strconv.Unquote(lit.Value); err == nil {
				out = append(out, s)
			}
		}
		return true
	})
	return out
}

func memberName(row string) string {
	return row[strings.LastIndex(row, ".")+1:]
}

type sourceEdit struct {
	from, to int
	text     string
}

func (s *sourceFile) replace(n ast.Node, text string) sourceEdit {
	return sourceEdit{s.offset(n.Pos()), s.offset(n.End()), text}
}

func (s *sourceFile) dropElement(n ast.Node) sourceEdit {
	end := s.offset(n.End())
	rest := s.src[end:]
	if trimmed := strings.TrimLeft(string(rest), " \t"); strings.HasPrefix(trimmed, ",") {
		end += len(rest) - len(trimmed) + 1
	}
	return sourceEdit{s.offset(n.Pos()), end, ""}
}

func (s *sourceFile) apply(edits ...sourceEdit) []byte {
	slices.SortFunc(edits, func(a, b sourceEdit) int { return b.from - a.from })
	out := slices.Clone(s.src)
	for _, e := range edits {
		out = slices.Concat(out[:e.from], []byte(e.text), out[e.to:])
	}
	return out
}
