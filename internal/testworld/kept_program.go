package testworld

import (
	"crypto/sha256"
	"encoding/hex"
	"os"
	"path/filepath"

	"github.com/victorarias/attn/internal/fakeagent"
)

// keptProgram answers the path of one script that every test process of the machine shares and that stays between
// runs. macOS checks each new executable file before its first start, one file at a time: 0.1 to 0.3 s on a quiet
// Mac, 14 to 72 s while a landing starts its test programs (2026-12-27). A file that started before, also through a
// new symlink, starts in 0.01 s. A script that names a folder of one run does not belong here.
func keptProgram(name, script string) (string, error) {
	cache, err := os.UserCacheDir()
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256([]byte(script))
	path := filepath.Join(cache, "attn", "test-programs", hex.EncodeToString(sum[:]), name)
	if _, err := os.Stat(path); err == nil {
		return path, nil
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return "", err
	}
	return path, fakeagent.WriteExecutable(path, []byte(script), 0o555)
}

// linkKeptProgram puts the kept script at path, in place of what is there.
func linkKeptProgram(path, script string) error {
	kept, err := keptProgram(filepath.Base(path), script)
	if err != nil {
		return err
	}
	if err := os.Remove(path); err != nil && !os.IsNotExist(err) {
		return err
	}
	return os.Symlink(kept, path)
}
