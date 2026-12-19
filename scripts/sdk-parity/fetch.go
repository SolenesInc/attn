package main

import (
	"archive/tar"
	"compress/gzip"
	"crypto/sha512"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
)

const (
	registry      = "https://registry.npmjs.org/"
	sdkPackage    = "@anthropic-ai/claude-agent-sdk"
	changelogRepo = "https://github.com/anthropics/claude-agent-sdk-typescript"
)

var pinnedTools = []string{"typescript", "zod"}

type packageVersion struct {
	Name              string            `json:"name"`
	Version           string            `json:"version"`
	ClaudeCodeVersion string            `json:"claudeCodeVersion"`
	Engines           map[string]string `json:"engines"`
	Dist              struct {
		Tarball      string `json:"tarball"`
		Integrity    string `json:"integrity"`
		UnpackedSize int64  `json:"unpackedSize"`
	} `json:"dist"`
}

type fetched struct {
	SDK          string `json:"sdk"`
	CLI          string `json:"cli"`
	CLIPackage   string `json:"cli_package"`
	SDKIntegrity string `json:"sdk_integrity"`
	CLIIntegrity string `json:"cli_integrity"`
	SDKBytes     int64  `json:"sdk_unpacked_bytes"`
	CLIBytes     int64  `json:"cli_unpacked_bytes"`
	Node         string `json:"node"`
	EnginesNode  string `json:"engines_node"`
}

func cacheDir() (string, error) {
	home, err := os.UserHomeDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(home, ".cache", "attn-sdk-parity"), nil
}

func versionDir(sdk string) (string, error) {
	cache, err := cacheDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(cache, sdk), nil
}

func fetchCommand(args []string) error {
	sdk := ""
	switch len(args) {
	case 0:
		p, err := readPin()
		if err != nil {
			return err
		}
		sdk = p.SDK
	case 1:
		sdk = args[0]
	default:
		return errors.New("usage: sdk-parity fetch [sdk-version]")
	}
	f, err := fetch(sdk)
	if err != nil {
		return err
	}
	encoded, _ := json.MarshalIndent(f, "", "  ")
	fmt.Println(string(encoded))
	return nil
}

func fetch(sdk string) (fetched, error) {
	cache, err := cacheDir()
	if err != nil {
		return fetched{}, err
	}
	if err := os.MkdirAll(cache, 0o755); err != nil {
		return fetched{}, err
	}
	if err := fetchTools(cache); err != nil {
		return fetched{}, err
	}
	if err := updateChangelog(cache); err != nil {
		return fetched{}, err
	}
	final := filepath.Join(cache, sdk)
	if f, err := readFetched(final); err == nil {
		return f, nil
	}
	if _, err := os.Stat(final); err == nil {
		return fetched{}, fmt.Errorf("%s exists without fetched.json; delete it and fetch again", final)
	}
	tmp, err := os.MkdirTemp(cache, ".fetch-"+sdk+"-")
	if err != nil {
		return fetched{}, err
	}
	defer os.RemoveAll(tmp)
	f, err := fetchInto(tmp, sdk)
	if err != nil {
		return fetched{}, err
	}
	if err := os.Chmod(tmp, 0o755); err != nil {
		return fetched{}, err
	}
	if err := os.Rename(tmp, final); err != nil {
		return fetched{}, err
	}
	return f, nil
}

func fetchInto(dir, sdk string) (fetched, error) {
	meta, err := packageMeta(sdkPackage, sdk)
	if err != nil {
		return fetched{}, err
	}
	platform, err := platformPackage()
	if err != nil {
		return fetched{}, err
	}
	cliMeta, err := packageMeta(platform, sdk)
	if err != nil {
		return fetched{}, err
	}
	download := filepath.Join(dir, "download")
	if err := os.Mkdir(download, 0o755); err != nil {
		return fetched{}, err
	}
	for _, p := range []struct {
		meta packageVersion
		into string
	}{{meta, "sdk"}, {cliMeta, "cli"}} {
		tarball, err := downloadChecked(p.meta, download)
		if err != nil {
			return fetched{}, err
		}
		if err := extract(tarball, filepath.Join(dir, p.into)); err != nil {
			return fetched{}, fmt.Errorf("extract %s: %w", p.meta.Name, err)
		}
	}
	if err := os.RemoveAll(download); err != nil {
		return fetched{}, err
	}
	cli := filepath.Join(dir, "cli", "claude")
	version, err := isolatedVersion(cli)
	if err != nil {
		return fetched{}, err
	}
	if version != meta.ClaudeCodeVersion {
		return fetched{}, fmt.Errorf("%s says it is %s; SDK %s names claudeCodeVersion %s", cli, version, sdk, meta.ClaudeCodeVersion)
	}
	node, err := exec.Command("node", "--version").Output()
	if err != nil {
		return fetched{}, fmt.Errorf("node --version: %w", err)
	}
	f := fetched{
		SDK: sdk, CLI: version, CLIPackage: platform,
		SDKIntegrity: meta.Dist.Integrity, CLIIntegrity: cliMeta.Dist.Integrity,
		SDKBytes: meta.Dist.UnpackedSize, CLIBytes: cliMeta.Dist.UnpackedSize,
		Node: strings.TrimSpace(string(node)), EnginesNode: meta.Engines["node"],
	}
	encoded, _ := json.MarshalIndent(f, "", "  ")
	return f, os.WriteFile(filepath.Join(dir, "fetched.json"), append(encoded, '\n'), 0o644)
}

func readFetched(dir string) (fetched, error) {
	data, err := os.ReadFile(filepath.Join(dir, "fetched.json"))
	if err != nil {
		return fetched{}, err
	}
	var f fetched
	return f, json.Unmarshal(data, &f)
}

func fetchTools(cache string) error {
	for _, name := range pinnedTools {
		if err := fetchTool(cache, name); err != nil {
			return err
		}
	}
	return nil
}

func fetchTool(cache, name string) error {
	version, err := toolVersion(name)
	if err != nil {
		return err
	}
	final := filepath.Join(cache, "tools", name+"-"+version)
	if _, err := os.Stat(final); err == nil {
		return nil
	}
	if err := os.MkdirAll(filepath.Dir(final), 0o755); err != nil {
		return err
	}
	tmp, err := os.MkdirTemp(filepath.Dir(final), ".fetch-"+name+"-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(tmp)
	meta, err := packageMeta(name, version)
	if err != nil {
		return err
	}
	tarball, err := downloadChecked(meta, tmp)
	if err != nil {
		return err
	}
	if err := extract(tarball, filepath.Join(tmp, "package")); err != nil {
		return err
	}
	return os.Rename(filepath.Join(tmp, "package"), final)
}

func toolDir(cache, name string) (string, error) {
	version, err := toolVersion(name)
	if err != nil {
		return "", err
	}
	return filepath.Join(cache, "tools", name+"-"+version), nil
}

func toolVersion(name string) (string, error) {
	data, err := os.ReadFile(filepath.Join(repoRoot(), "scripts", "sdk-parity", "node", name+".version"))
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(string(data)), nil
}

func updateChangelog(cache string) error {
	dir := filepath.Join(cache, "changelog")
	if _, err := os.Stat(filepath.Join(dir, ".git")); err != nil {
		return gitRun("", "clone", "--quiet", "--depth", "1", changelogRepo, dir)
	}
	if err := gitRun(dir, "fetch", "--quiet", "--depth", "1", "origin", "HEAD"); err != nil {
		return err
	}
	return gitRun(dir, "reset", "--quiet", "--hard", "FETCH_HEAD")
}

func gitRun(dir string, args ...string) error {
	cmd := exec.Command("git", args...)
	cmd.Dir = dir
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("git %s: %w: %s", strings.Join(args, " "), err, out)
	}
	return nil
}

func platformPackage() (string, error) {
	arch := map[string]string{"amd64": "x64", "arm64": "arm64"}[runtime.GOARCH]
	if arch == "" || (runtime.GOOS != "linux" && runtime.GOOS != "darwin") {
		return "", fmt.Errorf("no Claude Code package for %s/%s", runtime.GOOS, runtime.GOARCH)
	}
	return sdkPackage + "-" + runtime.GOOS + "-" + arch, nil
}

func packageMeta(name, version string) (packageVersion, error) {
	resp, err := http.Get(registry + strings.Replace(name, "/", "%2f", 1) + "/" + version)
	if err != nil {
		return packageVersion{}, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return packageVersion{}, fmt.Errorf("npm registry: %s@%s: %s", name, version, resp.Status)
	}
	var meta packageVersion
	if err := json.NewDecoder(resp.Body).Decode(&meta); err != nil {
		return packageVersion{}, err
	}
	if meta.Dist.Tarball == "" || !strings.HasPrefix(meta.Dist.Integrity, "sha512-") {
		return packageVersion{}, fmt.Errorf("npm registry: %s@%s has no tarball with a sha512 integrity", name, version)
	}
	return meta, nil
}

// publishedPairs reads the platform package's published 0.3.N releases, each paired with CLI 2.1.N, ascending,
// and the one npm's latest tag names.
func publishedPairs() (numbers []int, latest int, err error) {
	platform, err := platformPackage()
	if err != nil {
		return nil, 0, err
	}
	req, err := http.NewRequest(http.MethodGet, registry+strings.Replace(platform, "/", "%2f", 1), nil)
	if err != nil {
		return nil, 0, err
	}
	req.Header.Set("Accept", "application/vnd.npm.install-v1+json")
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return nil, 0, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil, 0, fmt.Errorf("npm registry: %s: %s", platform, resp.Status)
	}
	var doc struct {
		DistTags map[string]string `json:"dist-tags"`
		Versions map[string]any    `json:"versions"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&doc); err != nil {
		return nil, 0, err
	}
	for v := range doc.Versions {
		if n, ok := pairNumber(v, sdkSeries); ok {
			numbers = append(numbers, n)
		}
	}
	slices.Sort(numbers)
	latest, ok := pairNumber(doc.DistTags["latest"], sdkSeries)
	if !ok {
		return nil, 0, fmt.Errorf("npm registry: %s's latest tag %q is not a %sN release", platform, doc.DistTags["latest"], sdkSeries)
	}
	return numbers, latest, nil
}

// SDK 0.3.N pins CLI 2.1.N (measured for every release from 0.3.300 to 0.3.353), so a release number names both.
const (
	sdkSeries = "0.3."
	cliSeries = "2.1."
)

func pairNumber(version, series string) (int, bool) {
	rest, ok := strings.CutPrefix(version, series)
	if !ok {
		return 0, false
	}
	n, err := strconv.Atoi(rest)
	return n, err == nil
}

func downloadChecked(meta packageVersion, dir string) (string, error) {
	resp, err := http.Get(meta.Dist.Tarball)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("download %s: %s", meta.Dist.Tarball, resp.Status)
	}
	path := filepath.Join(dir, filepath.Base(meta.Dist.Tarball))
	out, err := os.Create(path)
	if err != nil {
		return "", err
	}
	defer out.Close()
	sum := sha512.New()
	if _, err := io.Copy(io.MultiWriter(out, sum), resp.Body); err != nil {
		return "", err
	}
	if got := "sha512-" + base64.StdEncoding.EncodeToString(sum.Sum(nil)); got != meta.Dist.Integrity {
		return "", fmt.Errorf("%s: integrity %s, want %s", meta.Dist.Tarball, got, meta.Dist.Integrity)
	}
	return path, out.Close()
}

func extract(tarball, into string) error {
	file, err := os.Open(tarball)
	if err != nil {
		return err
	}
	defer file.Close()
	unzipped, err := gzip.NewReader(file)
	if err != nil {
		return err
	}
	archive := tar.NewReader(unzipped)
	for {
		header, err := archive.Next()
		if errors.Is(err, io.EOF) {
			return nil
		}
		if err != nil {
			return err
		}
		rel, ok := strings.CutPrefix(filepath.ToSlash(filepath.Clean(header.Name)), "package/")
		if !ok || !filepath.IsLocal(rel) {
			return fmt.Errorf("unexpected entry %q", header.Name)
		}
		path := filepath.Join(into, filepath.FromSlash(rel))
		switch header.Typeflag {
		case tar.TypeDir:
			if err := os.MkdirAll(path, 0o755); err != nil {
				return err
			}
		case tar.TypeReg:
			if err := writeEntry(path, archive, header.FileInfo().Mode().Perm()|0o600); err != nil {
				return err
			}
		default:
			return fmt.Errorf("unexpected entry type %c for %q", header.Typeflag, header.Name)
		}
	}
}

func writeEntry(path string, r io.Reader, mode os.FileMode) error {
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	out, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, mode)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, r); err != nil {
		out.Close()
		return err
	}
	return out.Close()
}
