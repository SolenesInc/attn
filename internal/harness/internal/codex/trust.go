package codex

import (
	"bytes"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"

	"github.com/BurntSushi/toml"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/toolhome"
)

const codexTrusted = "trusted"

type codexFolderTrust struct {
	path       string
	repository string
	saved      string
}

func (r *codexShared) readCodexFolderTrust(path string) (codexFolderTrust, error) {
	config, err := readCodexTrust(codexConfigPath(harness.UserEnv(r.host)))
	if err != nil {
		return codexFolderTrust{}, err
	}
	return assessCodexFolderTrust(path, config), nil
}

func assessCodexFolderTrust(path string, config *codexTrustConfig) codexFolderTrust {
	trust := codexFolderTrust{path: path, repository: path}
	if top := git.RepositoryTop(path); top != "" {
		if worktrees := git.RepositoryWorktrees(top); len(worktrees) > 0 {
			trust.repository = worktrees[0]
		}
	}
	if trust.saved = config.level(path); trust.saved == "" {
		trust.saved = config.level(trust.repository)
	}
	return trust
}

func (t codexFolderTrust) known(userTrusts bool) bool {
	return t.saved == codexTrusted || t.saved == "" && userTrusts
}

func (h codexHarness) trustCodexFolder(folder string) error {
	h.trust.Lock()
	defer h.trust.Unlock()
	config, err := readCodexTrust(codexConfigPath(harness.UserEnv(h.host)))
	if err != nil {
		return err
	}
	if config.level(folder) != "" {
		return nil
	}
	return config.addTrusted(folder)
}

func (h codexHarness) refuseUnknownCodexFolder(cwd string, userTrusts bool) error {
	h.trust.Lock()
	defer h.trust.Unlock()
	config, err := readCodexTrust(codexConfigPath(harness.UserEnv(h.host)))
	if err != nil {
		return err
	}
	return checkUnattendedCodexFolder(cwd, config, userTrusts)
}

func checkUnattendedCodexFolder(path string, config *codexTrustConfig, userTrusts bool) error {
	trust := assessCodexFolderTrust(path, config)
	switch {
	case trust.saved == codexTrusted:
		return nil
	case trust.saved != "":
		return fmt.Errorf("the Codex config saves %s as %s, so an automation does not run Codex there; trust the folder in Codex to let it run", trust.path, trust.saved)
	case !userTrusts:
		return &harness.FixableError{
			Message: fmt.Sprintf("%s is outside the projects folder and the Notebook, no agent has worked in it, its repository or another checkout of that repository in attn, and Codex does not trust it, so an automation will not trust it for you; open Codex there once and choose to trust it, or work there with any agent first", trust.path),
			Fix:     harness.Fix{Harness: codexID, Dir: trust.repository},
		}
	}
	return nil
}

func codexHome(env []string) string {
	if home := strings.TrimSpace(launchenv.Lookup(env, "CODEX_HOME")); home != "" {
		return home
	}
	home, err := toolhome.Dir()
	if err != nil {
		return ""
	}
	return filepath.Join(home, ".codex")
}

func codexConfigPath(env []string) string {
	if home := codexHome(env); home != "" {
		return filepath.Join(home, "config.toml")
	}
	return ""
}

type codexTrustConfig struct {
	path string
	raw  []byte
	read struct {
		Projects map[string]struct {
			TrustLevel string `toml:"trust_level"`
		} `toml:"projects"`
	}
}

func readCodexTrust(path string) (*codexTrustConfig, error) {
	if path == "" {
		return nil, errors.New("cannot find Codex's config to check folder trust: no CODEX_HOME and no home directory")
	}
	raw, err := os.ReadFile(path)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return nil, fmt.Errorf("read Codex's config to check folder trust: %w", err)
	}
	config, err := parseCodexTrust(path, raw)
	if err != nil {
		return nil, fmt.Errorf("parse Codex's config %s to check folder trust: %w", path, err)
	}
	return config, nil
}

func (c *codexTrustConfig) level(folder string) string {
	if project, ok := c.read.Projects[folder]; ok {
		return project.TrustLevel
	}
	if resolved, err := filepath.EvalSymlinks(folder); err == nil {
		return c.read.Projects[resolved].TrustLevel
	}
	return ""
}

func (c *codexTrustConfig) addTrusted(folder string) error {
	if resolved, err := filepath.EvalSymlinks(folder); err == nil {
		folder = resolved
	}
	var entry bytes.Buffer
	if len(c.raw) > 0 {
		if !bytes.HasSuffix(c.raw, []byte("\n")) {
			entry.WriteString("\n")
		}
		entry.WriteString("\n")
	}
	fmt.Fprintf(&entry, "[projects.%s]\ntrust_level = %q\n", tomlBasicString(folder), codexTrusted)
	appended, err := parseCodexTrust(c.path, append(bytes.Clone(c.raw), entry.Bytes()...))
	if err != nil || appended.level(folder) != codexTrusted {
		return fmt.Errorf("cannot add trust for %s to Codex's config %s: %v", folder, c.path, err)
	}
	if err := os.MkdirAll(filepath.Dir(c.path), 0o700); err != nil {
		return fmt.Errorf("add trust for %s to Codex's config: %w", folder, err)
	}
	f, err := os.OpenFile(c.path, os.O_WRONLY|os.O_APPEND|os.O_CREATE, 0o600)
	if err != nil {
		return fmt.Errorf("add trust for %s to Codex's config: %w", folder, err)
	}
	if _, err := f.Write(entry.Bytes()); err != nil {
		_ = f.Close()
		return fmt.Errorf("add trust for %s to Codex's config: %w", folder, err)
	}
	return f.Close()
}

func parseCodexTrust(path string, raw []byte) (*codexTrustConfig, error) {
	config := &codexTrustConfig{path: path, raw: raw}
	if _, err := toml.Decode(string(raw), &config.read); err != nil {
		return nil, err
	}
	return config, nil
}

func tomlBasicString(s string) string {
	var b strings.Builder
	b.WriteByte('"')
	for _, r := range s {
		switch {
		case r == '"' || r == '\\':
			b.WriteByte('\\')
			b.WriteRune(r)
		case r < 0x20 || r == 0x7f:
			fmt.Fprintf(&b, `\u%04X`, r)
		default:
			b.WriteRune(r)
		}
	}
	b.WriteByte('"')
	return b.String()
}
