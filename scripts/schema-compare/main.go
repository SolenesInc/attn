// Command schema-compare makes folders of databases, lets Go and Rust open a copy of each, and compares every file, table,
// index, trigger and row that they leave. Then each opens what the other left.
//
//	cargo build --manifest-path rust/Cargo.toml -p attn-schema --example open_store
//	go run ./scripts/schema-compare -rust rust/target/debug/examples/open_store
package main

import (
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"io/fs"
	"log"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/store"
)

type scenario struct {
	name  string
	setup func(dir string) error
	// mode is how both open the folder: upgraded (the default), current or check.
	mode string
	// fullLog gives the run a stderr that cannot be written, as a log on a full disk.
	fullLog bool
	// env is set for both opens, with <dir> standing for the folder that is opened.
	env map[string]string
}

func withEnv(env map[string]string, dir string, open func()) {
	for name, value := range env {
		before, was := os.LookupEnv(name)
		defer func() {
			if was {
				_ = os.Setenv(name, before)
			} else {
				_ = os.Unsetenv(name)
			}
		}()
		if value == "<unset>" {
			_ = os.Unsetenv(name)
			continue
		}
		_ = os.Setenv(name, strings.NewReplacer("<dir>", dir, "<tree>", tree(dir)).Replace(value))
	}
	open()
}

type outcome struct {
	From   int    `json:"from"`
	To     int    `json:"to"`
	Backup string `json:"backup"`
	Error  string `json:"error"`
}

func openGo(mode, dir string) (result outcome) {
	path := filepath.Join(dir, store.HomeDBFileName)
	var err error
	switch mode {
	case "upgraded":
		var opened *store.Store
		var upgrade store.SchemaUpgrade
		opened, upgrade, err = store.Open(path)
		result = outcome{From: upgrade.From, To: upgrade.To, Backup: upgrade.BackupPath}
		if err == nil {
			err = opened.Close()
		}
	case "current":
		var opened *store.Store
		opened, err = store.OpenCurrent(path)
		if err == nil {
			latest := store.LatestSchemaVersion()
			result = outcome{From: latest, To: latest}
			err = opened.Close()
		}
	case "check":
		err = store.CheckSchema(path)
	case "copy":
		err = copyGo(path)
	default:
		if moved, ok := strings.CutPrefix(mode, "pin:"); ok {
			result.Backup, err = pinGo(path, moved)
		} else if version, ok := strings.CutPrefix(mode, "to:"); ok {
			err = upgradeGoTo(path, version)
		} else {
			err = pruneGo(mode, path)
		}
	}
	if err != nil {
		result.Error = err.Error()
	}
	return result
}

func copyGo(path string) error {
	opened, err := store.OpenCurrent(path)
	if err != nil {
		return err
	}
	defer opened.Close()
	taken, err := opened.BackupNow(context.Background(), filepath.Join(filepath.Dir(path), "copies"))
	if err != nil {
		return err
	}
	if err := os.Rename(taken, filepath.Join(filepath.Dir(path), "copy.db")); err != nil {
		return err
	}
	return os.RemoveAll(filepath.Dir(taken))
}

// upgradeGoTo stops at a version, so that a migration is compared without the ones after it.
func upgradeGoTo(path, version string) error {
	through, err := strconv.Atoi(version)
	if err != nil {
		return err
	}
	db, err := store.OpenDBAtSchemaVersion(path, through)
	if err != nil {
		return err
	}
	return db.Close()
}

func pinGo(path, moved string) (string, error) {
	opened, err := store.OpenCurrent(path)
	if err != nil {
		return "", err
	}
	defer opened.Close()
	from, to, _ := strings.Cut(moved, ":")
	changed, err := opened.PinOutpost(from, to, "key", "daemon")
	if err != nil {
		return "", err
	}
	return fmt.Sprintf("%t %t %t %t %t %v", changed.Sessions, changed.Asks, changed.Settings, changed.GardenDispatches, changed.GardenBeds, changed.DesktopProfiles), nil
}

func pruneGo(mode, path string) error {
	which, count, _ := strings.Cut(mode, ":")
	keep, err := strconv.Atoi(count)
	if err != nil {
		return err
	}
	dir := store.BackupDirForDatabase(path)
	protected := map[string]struct{}{filepath.Join(dir, "attn-20200101-000001.db"): {}}
	if which == "prune" {
		return store.PruneBackups(dir, keep, protected)
	}
	return store.PrunePremigrationBackups(dir, keep, protected)
}

func openRust(binary, mode, dir string, fullLog bool) (outcome, error) {
	command := exec.Command(binary, mode, filepath.Join(dir, store.HomeDBFileName))
	var stderr strings.Builder
	command.Stderr = &stderr
	if fullLog {
		full, err := os.OpenFile("/dev/full", os.O_WRONLY, 0)
		if err != nil {
			return outcome{}, err
		}
		defer full.Close()
		command.Stderr = full
	}
	printed, err := command.Output()
	var result outcome
	if decodeErr := json.Unmarshal(printed, &result); decodeErr != nil {
		return result, fmt.Errorf("%s %s: %v: %s%s", binary, mode, err, printed, stderr.String())
	}
	return result, nil
}

func copyFolder(from, to string) error {
	return filepath.WalkDir(from, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		relative, err := filepath.Rel(from, path)
		if err != nil {
			return err
		}
		target := filepath.Join(to, relative)
		info, err := entry.Info()
		if err != nil {
			return err
		}
		if entry.IsDir() {
			return os.MkdirAll(target, info.Mode().Perm())
		}
		source, err := os.Open(path)
		if err != nil {
			return err
		}
		defer source.Close()
		destination, err := os.OpenFile(target, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, info.Mode().Perm())
		if err != nil {
			return err
		}
		if _, err := io.Copy(destination, source); err != nil {
			destination.Close()
			return err
		}
		return destination.Close()
	})
}

func compare(binary, work string, s scenario) (problems []string, err error) {
	mode := s.mode
	if mode == "" {
		mode = "upgraded"
	}
	started := time.Now()
	fixture, goDir, rustDir := filepath.Join(work, "fixture"), filepath.Join(work, "go"), filepath.Join(work, "rust")
	if err := os.MkdirAll(fixture, 0o700); err != nil {
		return nil, err
	}
	if err := s.setup(fixture); err != nil {
		return nil, fmt.Errorf("setup: %w", err)
	}
	for _, dir := range []string{goDir, rustDir} {
		if err := copyFolder(fixture, dir); err != nil {
			return nil, err
		}
	}
	// A fixture's own ids and times stay as they are; only what the two runs make is normalized.
	made := normalizer{since: started.Add(time.Hour), known: map[string]bool{}, keepIDs: true}
	before, err := made.dump(fixture)
	if err != nil {
		return nil, err
	}
	n := normalizer{since: started, known: map[string]bool{}}
	for _, line := range before {
		for _, id := range idPattern.FindAllString(line, -1) {
			n.known[id] = true
		}
	}

	var goResult, rustResult outcome
	withEnv(s.env, goDir, func() { goResult = openGo(mode, goDir) })
	withEnv(s.env, rustDir, func() { rustResult, err = openRust(binary, mode, rustDir, s.fullLog) })
	if err != nil {
		return nil, err
	}
	written := func(result outcome, dir string) string {
		result.Backup = n.fileName(result.Backup)
		text := fmt.Sprintf("from=%d to=%d backup=%s error=%s", result.From, result.To, result.Backup, result.Error)
		return n.masked(n.stamps(strings.ReplaceAll(text, dir, "<dir>")))
	}
	if g, r := written(goResult, goDir), written(rustResult, rustDir); g != r {
		problems = append(problems, "answers differ\n  go:   "+g+"\n  rust: "+r)
	}
	goDump, err := n.dump(goDir)
	if err != nil {
		return nil, err
	}
	rustDump, err := n.dump(rustDir)
	if err != nil {
		return nil, err
	}
	onlyGo, onlyRust := difference(goDump, rustDump)
	for _, line := range onlyGo {
		problems = append(problems, "only go:   "+line)
	}
	for _, line := range onlyRust {
		problems = append(problems, "only rust: "+line)
	}

	if goResult.Error == "" && rustResult.Error == "" && (mode == "upgraded" || mode == "current") {
		crossed, err := openRust(binary, "current", goDir, false)
		if err != nil {
			return nil, err
		}
		if crossed.Error != "" {
			problems = append(problems, "Rust does not open what Go left: "+crossed.Error)
		}
		if crossed := openGo("current", rustDir); crossed.Error != "" {
			problems = append(problems, "Go does not open what Rust left: "+crossed.Error)
		}
	}
	return problems, nil
}

func main() {
	rust := flag.String("rust", "", "the open_store example of rust/attn-schema")
	only := flag.String("only", "", "run the scenarios whose name matches")
	killer := flag.String("crash", "", "a program that runs `N command...` and stops the command at its Nth change of a file")
	points := flag.Int("points", 120, "stops per side and folder with -crash")
	keep := flag.Bool("keep", false, "keep the folders of the scenarios that differ")
	shown := flag.Int("lines", 20, "differences shown for each scenario")
	verbose := flag.Bool("v", false, "show the store's log")
	flag.Parse()
	binary, err := filepath.Abs(*rust)
	if err != nil || *rust == "" {
		log.Fatal("-rust is required")
	}
	if !*verbose {
		log.SetOutput(io.Discard)
	}
	matching := regexp.MustCompile(*only)
	root, err := os.MkdirTemp("", "attn-schema-compare-")
	if err != nil {
		fail(err)
	}
	// Migrations read the data folder, and a shell inside attn names the production one.
	if err := errors.Join(os.Unsetenv("ATTN_DB_PATH"), os.Setenv("ATTN_DATA_DIR", filepath.Join(root, "data"))); err != nil {
		fail(err)
	}
	all := scenarios()
	if *killer != "" {
		if all, err = crashScenarios(*killer, binary, *points, crashFixtures()); err != nil {
			fail(err)
		}
	}
	ran, differing := 0, 0
	for number, s := range all {
		if !matching.MatchString(s.name) {
			continue
		}
		ran++
		work := filepath.Join(root, fmt.Sprint(number))
		problems, err := compare(binary, work, s)
		if err != nil {
			problems = []string{err.Error()}
		}
		if len(problems) == 0 {
			_ = os.RemoveAll(work)
			continue
		}
		differing++
		fmt.Printf("DIFFERS %s (%d)\n", s.name, len(problems))
		for i, problem := range problems {
			if i == *shown {
				break
			}
			fmt.Println(" ", truncated(problem))
		}
		if !*keep {
			_ = os.RemoveAll(work)
		} else {
			fmt.Println("  kept in", work)
		}
	}
	if !*keep || differing == 0 {
		_ = os.RemoveAll(root)
	}
	fmt.Printf("%d scenarios, %d differ\n", ran, differing)
	if differing > 0 {
		os.Exit(1)
	}
}

func truncated(line string) string {
	if len(line) > 400 {
		return line[:400] + "…"
	}
	return line
}

func fail(err error) {
	fmt.Fprintln(os.Stderr, err)
	os.Exit(1)
}
