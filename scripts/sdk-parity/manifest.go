package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"sort"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/sdkparity"
)

func manifestCommand(args []string) error {
	if len(args) != 1 {
		return errors.New("usage: sdk-parity manifest <sdk-version>")
	}
	version := args[0]
	f, err := fetch(version)
	if err != nil {
		return err
	}
	cache, err := cacheDir()
	if err != nil {
		return err
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	m, err := buildManifest(cache, f, p.Floor)
	if err != nil {
		return err
	}
	path := filepath.Join(corpusDir(), "manifest.json")
	before, _ := os.ReadFile(path)
	if err := os.WriteFile(path, m.Encode(), 0o644); err != nil {
		return err
	}
	fmt.Printf("wrote %s: %d rows for SDK %s with CLI %s\n", path, len(m.Rows), m.SDK, m.ClaudeCodeVersion)
	if old, err := sdkparity.ReadManifest(before); err == nil && len(before) > 0 {
		printManifestDiff(old, m)
	}
	return nil
}

func buildManifest(cache string, f fetched, floor string) (sdkparity.Manifest, error) {
	sdkDir := filepath.Join(cache, f.SDK, "sdk")
	m := sdkparity.Manifest{SDK: f.SDK, ClaudeCodeVersion: f.CLI}
	declared, err := declarationRows(cache, sdkDir)
	if err != nil {
		return m, err
	}
	m.Rows = append(m.Rows, declared...)
	packaged, err := packageRows(sdkDir)
	if err != nil {
		return m, err
	}
	m.Rows = append(m.Rows, packaged...)
	cited, err := citedChangelogRows()
	if err != nil {
		return m, err
	}
	changelog, err := changelogRows(filepath.Join(cache, "changelog", "CHANGELOG.md"), f.SDK, floor, cited)
	if err != nil {
		return m, err
	}
	m.Rows = append(m.Rows, changelog...)
	m.Sort()
	recordings, err := committedRecordings()
	if err != nil {
		return m, err
	}
	m.Rows = append(m.Rows, m.CaptureRows(recordings)...)
	m.Sort()
	for i := 1; i < len(m.Rows); i++ {
		if m.Rows[i].ID == m.Rows[i-1].ID {
			return m, fmt.Errorf("two sources give row %s", m.Rows[i].ID)
		}
	}
	return m, nil
}

func declarationRows(cache, sdkDir string) ([]sdkparity.ManifestRow, error) {
	typescript, err := toolDir(cache, "typescript")
	if err != nil {
		return nil, err
	}
	node, err := nodeBinary()
	if err != nil {
		return nil, err
	}
	cmd := exec.Command(node, filepath.Join(repoRoot(), "scripts", "sdk-parity", "node", "dts.mjs"), sdkDir, typescript)
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	out, err := cmd.Output()
	if err != nil {
		return nil, fmt.Errorf("dts.mjs: %w: %s", err, stderr.String())
	}
	var rows []sdkparity.ManifestRow
	return rows, json.Unmarshal(out, &rows)
}

func packageRows(sdkDir string) ([]sdkparity.ManifestRow, error) {
	var pkg struct {
		Exports           map[string]json.RawMessage `json:"exports"`
		ClaudeCodeVersion string                     `json:"claudeCodeVersion"`
	}
	if err := readJSON(filepath.Join(sdkDir, "package.json"), &pkg); err != nil {
		return nil, err
	}
	var compat struct {
		SDKCompat struct {
			HarnessSchema json.RawMessage `json:"harnessSchema"`
		} `json:"sdkCompat"`
	}
	if err := readJSON(filepath.Join(sdkDir, "manifest.json"), &compat); err != nil {
		return nil, err
	}
	rows := []sdkparity.ManifestRow{{ID: "meta:claudeCodeVersion", Kind: "meta", Hash: sdkparity.RowHash(pkg.ClaudeCodeVersion)}}
	if compat.SDKCompat.HarnessSchema != nil {
		rows = append(rows, sdkparity.ManifestRow{ID: "meta:sdkCompat.harnessSchema", Kind: "meta", Hash: sdkparity.RowHash(string(compat.SDKCompat.HarnessSchema))})
	}
	for path, conditions := range pkg.Exports {
		var compact bytes.Buffer
		if err := json.Compact(&compact, conditions); err != nil {
			return nil, err
		}
		rows = append(rows, sdkparity.ManifestRow{ID: "entry:" + path, Kind: "entry", Hash: sdkparity.RowHash(compact.String())})
	}
	return rows, nil
}

func readJSON(path string, into any) error {
	data, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	if err := json.Unmarshal(data, into); err != nil {
		return fmt.Errorf("%s: %w", path, err)
	}
	return nil
}

func changelogRows(path, sdk, floor string, cited map[string]bool) ([]sdkparity.ManifestRow, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	inWindow, err := changelogWindow(sdk, floor)
	if err != nil {
		return nil, err
	}
	var rows []sdkparity.ManifestRow
	release, entry := "", []string(nil)
	n := 0
	flush := func() {
		if len(entry) == 0 {
			return
		}
		n++
		id := fmt.Sprintf("changelog:%s#%d", release, n)
		if inWindow(release) || cited[id] {
			rows = append(rows, sdkparity.ManifestRow{
				ID: id, Kind: "changelog",
				Hash: sdkparity.RowHash(strings.Join(strings.Fields(strings.Join(entry, " ")), " ")),
			})
		}
		entry = nil
	}
	scanner := bufio.NewScanner(file)
	for scanner.Scan() {
		line := scanner.Text()
		switch {
		case strings.HasPrefix(line, "## "):
			flush()
			release, n = strings.TrimSpace(strings.TrimPrefix(line, "## ")), 0
		case strings.HasPrefix(line, "- "):
			flush()
			entry = []string{strings.TrimPrefix(line, "- ")}
		case entry != nil && strings.TrimSpace(line) != "" && (strings.HasPrefix(line, " ") || strings.HasPrefix(line, "\t")):
			entry = append(entry, line)
		default:
			flush()
		}
	}
	flush()
	if err := scanner.Err(); err != nil {
		return nil, err
	}
	if !slices.ContainsFunc(rows, func(r sdkparity.ManifestRow) bool { return strings.HasPrefix(r.ID, "changelog:"+sdk+"#") }) {
		return nil, fmt.Errorf("%s has no entries for %s; run sdk-parity fetch to update the clone", path, sdk)
	}
	return rows, nil
}

func citedChangelogRows() (map[string]bool, error) {
	names, err := allScenarios()
	if err != nil {
		return nil, err
	}
	cited := map[string]bool{}
	for _, name := range names {
		path := filepath.Join(corpusDir(), "scenarios", filepath.FromSlash(name)+".json")
		data, err := os.ReadFile(path)
		if err != nil {
			return nil, err
		}
		sc, err := sdkparity.ParseScenario(path, data, sdkparity.Manifest{})
		if err != nil {
			return nil, err
		}
		for _, entry := range sc.Changelog {
			cited["changelog:"+entry] = true
		}
	}
	return cited, nil
}

func changelogWindow(sdk, floor string) (func(string) bool, error) {
	top, err := patchOf(sdk)
	if err != nil {
		return nil, err
	}
	bottom := top - 1
	if floor != "" {
		if bottom, err = patchOf(floor); err != nil {
			return nil, err
		}
	}
	return func(release string) bool {
		n, err := patchOf(release)
		return err == nil && n > bottom && n <= top
	}, nil
}

func patchOf(version string) (int, error) {
	parts := strings.Split(version, ".")
	if len(parts) != 3 {
		return 0, fmt.Errorf("%q is not a version", version)
	}
	return strconv.Atoi(parts[2])
}

func committedRecordings() ([]sdkparity.Recording, error) {
	names, err := recordingNames()
	if err != nil {
		return nil, err
	}
	fsys := os.DirFS(filepath.Join(corpusDir(), "recordings"))
	var recordings []sdkparity.Recording
	for _, name := range names {
		r, err := sdkparity.ReadRecording(fsys, name)
		if err != nil {
			return nil, err
		}
		recordings = append(recordings, r)
	}
	return recordings, nil
}

func recordingNames() ([]string, error) {
	var names []string
	root := filepath.Join(corpusDir(), "recordings")
	err := filepath.WalkDir(root, func(path string, d os.DirEntry, err error) error {
		if err != nil || d.IsDir() || d.Name() != "meta.json" {
			return err
		}
		rel, _ := filepath.Rel(root, filepath.Dir(path))
		names = append(names, filepath.ToSlash(rel))
		return nil
	})
	sort.Strings(names)
	return names, err
}

func printManifestDiff(old, m sdkparity.Manifest) {
	before := map[string]sdkparity.ManifestRow{}
	for _, r := range old.Rows {
		before[r.ID] = r
	}
	var added, changed, docs []string
	for _, r := range m.Rows {
		was, ok := before[r.ID]
		delete(before, r.ID)
		switch {
		case !ok:
			added = append(added, r.ID)
		case was.Hash != r.Hash:
			changed = append(changed, r.ID)
		case was.Doc != r.Doc:
			docs = append(docs, r.ID)
		}
	}
	var removed []string
	for id := range before {
		removed = append(removed, id)
	}
	sort.Strings(removed)
	for _, group := range []struct {
		what string
		ids  []string
	}{{"added", added}, {"removed", removed}, {"changed", changed}, {"doc changed", docs}} {
		fmt.Printf("%s since %s: %d\n", group.what, old.SDK, len(group.ids))
		for _, id := range group.ids {
			fmt.Println("  " + id)
		}
	}
}
