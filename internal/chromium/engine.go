// Package chromium keeps the Chromium engine browser tiles can run on: the build engine.lock pins, downloaded into
// the data folder on demand.
package chromium

import (
	"context"
	_ "embed"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"

	"github.com/victorarias/attn/internal/download"
)

//go:embed engine.lock
var embeddedLock string

// lockEnv names a lock file that replaces engine.lock, as a test's fake server serves it.
const lockEnv = "ATTN_CHROMIUM_ENGINE_LOCK"

// Framework is the name of the engine in Dir.
const Framework = "Chromium Embedded Framework.framework"

var ErrNoEngine = errors.New("attn has no Chromium engine for " + runtime.GOOS + "/" + runtime.GOARCH)

type engine struct {
	version   string
	archive   download.Archive
	framework string
}

// Dir is the engine's folder in the data folder dataDir.
func Dir(dataDir string) string {
	return filepath.Join(dataDir, "programs", "chromium")
}

// Ready reports whether dataDir holds the engine attn pins.
func Ready(dataDir string) (bool, error) {
	e, err := pinned()
	if err != nil {
		return false, err
	}
	return download.Version(Dir(dataDir)) == e.version, nil
}

// Install downloads the engine attn pins into dataDir, unless dataDir holds it already.
func Install(ctx context.Context, dataDir string) error {
	e, err := pinned()
	if err != nil {
		return err
	}
	dir := Dir(dataDir)
	if download.Version(dir) == e.version {
		return nil
	}
	return download.Install(dir, e.version, func(scratch, into string) error {
		unpacked := filepath.Join(scratch, "unpacked")
		if err := download.Unpacked(ctx, e.archive, scratch, unpacked); err != nil {
			return err
		}
		if err := os.MkdirAll(into, 0o755); err != nil {
			return err
		}
		if err := os.Rename(filepath.Join(unpacked, e.framework), filepath.Join(into, Framework)); err != nil {
			return fmt.Errorf("the engine's archive holds no %s", e.framework)
		}
		return nil
	})
}

func pinned() (engine, error) {
	lock := embeddedLock
	if path := os.Getenv(lockEnv); path != "" {
		data, err := os.ReadFile(path)
		if err != nil {
			return engine{}, err
		}
		lock = string(data)
	}
	fields := map[string]string{}
	for line := range strings.Lines(lock) {
		line = strings.TrimSpace(line)
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		key, value, ok := strings.Cut(line, "=")
		if !ok {
			return engine{}, fmt.Errorf("the engine lock's line %q is not key=value", line)
		}
		fields[key] = value
	}
	platform := runtime.GOOS + "_" + runtime.GOARCH
	url, sha256, framework := fields["url_"+platform], fields["sha256_"+platform], fields["framework_"+platform]
	switch {
	case url == "":
		return engine{}, ErrNoEngine
	case fields["version"] == "" || sha256 == "" || framework == "":
		return engine{}, fmt.Errorf("the engine lock names no version, sha256 or framework for %s", platform)
	}
	return engine{version: fields["version"], archive: download.Archive{URL: url, Digest: "sha256:" + sha256}, framework: framework}, nil
}
