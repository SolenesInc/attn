// Command stamp-attnd copies a Rust attnd that no commit is part of and writes into the copy what the build is, so a
// new commit alone compiles nothing. On macOS it signs the copy again, ad hoc.
package main

import (
	"bytes"
	"log"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"

	"github.com/victorarias/attn/internal/buildinfo"
)

const usage = `usage: stamp-attnd BUILT OUTPUT
It reads ATTN_VERSION, ATTN_CHANNEL, ATTN_BUILD_TIME, ATTN_SOURCE_FINGERPRINT, ATTN_GIT_COMMIT,
ATTN_PTY_HOST_SNAPSHOT_FORMAT, ATTN_RELEASE_SOURCE and ATTN_REPOSITORY_PATH.`

func main() {
	log.SetFlags(0)
	log.SetPrefix("stamp-attnd: ")
	if len(os.Args) != 3 {
		log.Fatal(usage)
	}
	if err := stamp(os.Args[1], os.Args[2]); err != nil {
		log.Fatal(err)
	}
}

func stamp(built, output string) error {
	raw, err := os.ReadFile(built)
	if err != nil {
		return err
	}
	identity := buildinfo.DefaultOverride()
	for name, field := range map[string]*string{
		"ATTN_VERSION":                  &identity.Version,
		"ATTN_CHANNEL":                  &identity.Channel,
		"ATTN_BUILD_TIME":               &identity.BuildTime,
		"ATTN_SOURCE_FINGERPRINT":       &identity.SourceFingerprint,
		"ATTN_GIT_COMMIT":               &identity.GitCommit,
		"ATTN_PTY_HOST_SNAPSHOT_FORMAT": &identity.SnapshotFormat,
		"ATTN_RELEASE_SOURCE":           &identity.ReleaseSource,
		"ATTN_REPOSITORY_PATH":          &identity.RepositoryPath,
	} {
		value, set := os.LookupEnv(name)
		if !set {
			log.Fatalf("%s is not set\n%s", name, usage)
		}
		*field = value
	}
	stamped, err := buildinfo.Patch(raw, identity)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(output), 0o755); err != nil {
		return err
	}
	pending := output + ".new"
	if err := os.WriteFile(pending, stamped, 0o755); err != nil {
		return err
	}
	machO := bytes.HasPrefix(raw, []byte{0xcf, 0xfa, 0xed, 0xfe})
	if runtime.GOOS == "darwin" && machO {
		sign := exec.Command("/usr/bin/codesign", "--force", "--sign", "-", pending)
		sign.Stdout, sign.Stderr = os.Stderr, os.Stderr
		if err := sign.Run(); err != nil {
			return err
		}
	}
	return os.Rename(pending, output)
}
