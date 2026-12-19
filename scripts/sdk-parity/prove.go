package main

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

// proveCommand gathers the proof a family flip or the scaffold needs into one report: the port's and the harness's
// tests, the live tier on the pinned CLI and on the claude on PATH, and each family's planned rows. Named a family, it also fails on that
// family's planned rows and on its recorded scenarios not yet in force.
func proveCommand(args []string) error {
	flags := flag.NewFlagSet("prove", flag.ContinueOnError)
	outDir := flags.String("out", "", "write the report under this folder")
	if err := flags.Parse(args); err != nil {
		return err
	}
	family := flags.Arg(0)
	if family != "" && !slices.Contains(sdkparity.Families, family) {
		return fmt.Errorf("%s is not a family; the families are %s", family, strings.Join(sdkparity.Families, ", "))
	}
	dir := *outDir
	if dir == "" {
		dir = filepath.Join(runsDir(), "prove-"+time.Now().Format("20060102-150405"))
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	name := family
	if name == "" {
		name = "all"
	}
	reportPath := filepath.Join(dir, "prove-"+name+".txt")
	report, err := os.Create(reportPath)
	if err != nil {
		return err
	}
	defer report.Close()
	w := io.MultiWriter(os.Stdout, report)
	self, err := os.Executable()
	if err != nil {
		return err
	}
	var live []string
	if family != "" {
		live = append(live, "--family", family)
	}
	var failed []string
	own, err := exec.LookPath("claude")
	if err != nil {
		fmt.Fprintf(w, "== live on your own claude: FAILED: %v\n", err)
		failed = append(failed, "live on your own claude")
	}
	steps := []proveStep{
		{"tests", exec.Command(filepath.Join(repoRoot(), "scripts", "test-go.sh"), "--packages", "./internal/claudesdk/...", "./internal/sdkparity/...")},
		{"live on the pinned CLI", exec.Command(self, append([]string{"live"}, live...)...)},
	}
	if own != "" {
		steps = append(steps, proveStep{"live on your own claude", exec.Command(self, append([]string{"live", "--cli", own}, live...)...)})
	}
	for _, step := range steps {
		fmt.Fprintf(w, "== %s: %s\n", step.name, strings.Join(step.cmd.Args, " "))
		step.cmd.Dir, step.cmd.Stdout, step.cmd.Stderr = repoRoot(), w, w
		if err := step.cmd.Run(); err != nil {
			fmt.Fprintf(w, "== %s: FAILED: %v\n", step.name, err)
			failed = append(failed, step.name)
		}
	}
	fmt.Fprintln(w, "== rows")
	if err := proveRows(w, family); err != nil {
		fmt.Fprintf(w, "== rows: FAILED: %v\n", err)
		failed = append(failed, "rows")
	}
	fmt.Fprintf(w, "== report: %s\n", reportPath)
	if len(failed) > 0 {
		return fmt.Errorf("prove %s: %s failed; see %s", name, strings.Join(failed, ", "), reportPath)
	}
	return nil
}

type proveStep struct {
	name string
	cmd  *exec.Cmd
}

// proveRows prints each family's planned rows; for one family it lists them, with its recorded scenarios not in
// force, and fails when there are any.
func proveRows(w io.Writer, family string) error {
	m, err := loadManifest()
	if err != nil {
		return err
	}
	files, err := classificationFiles()
	if err != nil {
		return err
	}
	c := sdkparity.Classify(m, files)
	planned := map[string][]string{}
	for id, l := range c.Rows {
		if l.Status == sdkparity.Planned {
			planned[l.Family] = append(planned[l.Family], id)
		}
	}
	for _, l := range c.PlannedScenarios {
		planned[l.Family] = append(planned[l.Family], l.Pattern+" ("+l.Detail+")")
	}
	for _, f := range sdkparity.Families {
		if family == "" || f == family {
			fmt.Fprintf(w, "%s: %d planned rows\n", f, len(planned[f]))
		}
	}
	if family == "" {
		return nil
	}
	rows := planned[family]
	slices.Sort(rows)
	for _, id := range rows {
		fmt.Fprintf(w, "  planned: %s\n", id)
	}
	inForce, err := inForceScenarios(family)
	if err != nil {
		return err
	}
	names, err := allScenarios()
	if err != nil {
		return err
	}
	var pending []string
	for _, n := range names {
		if !strings.HasPrefix(n, family+"/") || slices.Contains(inForce, n) {
			continue
		}
		if _, err := os.Stat(filepath.Join(corpusDir(), "recordings", filepath.FromSlash(n), "meta.json")); err == nil {
			pending = append(pending, n)
			fmt.Fprintf(w, "  not in force: %s\n", n)
		}
	}
	if len(rows) > 0 || len(pending) > 0 {
		return errors.New(family + " has planned rows or scenarios not in force")
	}
	return nil
}
