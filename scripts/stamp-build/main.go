// Command stamp-build copies a finished Rust attnd or app that no commit is part of and writes into the copy what the
// build is, so a new commit alone compiles nothing. On macOS it signs the copy again, ad hoc.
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

const usage = `usage: stamp-build attnd|app BUILT OUTPUT
For both it reads ATTN_VERSION, ATTN_BUILD_TIME, ATTN_SOURCE_FINGERPRINT and ATTN_GIT_COMMIT.
For attnd also ATTN_CHANNEL, ATTN_PTY_HOST_SNAPSHOT_FORMAT, ATTN_RELEASE_SOURCE and ATTN_REPOSITORY_PATH.
For app also ATTN_APP_INSTANCE, ATTN_APP_WS_PORT and ATTN_APP_BUNDLE_ID.`

func main() {
	log.SetFlags(0)
	log.SetPrefix("stamp-build: ")
	if len(os.Args) != 4 {
		log.Fatal(usage)
	}
	patches := map[string]func([]byte) ([]byte, error){"attnd": patchAttnd, "app": patchApp}
	patch, known := patches[os.Args[1]]
	if !known {
		log.Fatal(usage)
	}
	if err := stamp(patch, os.Args[2], os.Args[3]); err != nil {
		log.Fatal(err)
	}
}

func input(name string) string {
	value, set := os.LookupEnv(name)
	if !set {
		log.Fatalf("%s is not set\n%s", name, usage)
	}
	return value
}

func patchAttnd(raw []byte) ([]byte, error) {
	return buildinfo.Patch(raw, buildinfo.Override{
		Version:           input("ATTN_VERSION"),
		Channel:           input("ATTN_CHANNEL"),
		BuildTime:         input("ATTN_BUILD_TIME"),
		SourceFingerprint: input("ATTN_SOURCE_FINGERPRINT"),
		GitCommit:         input("ATTN_GIT_COMMIT"),
		SnapshotFormat:    input("ATTN_PTY_HOST_SNAPSHOT_FORMAT"),
		ReleaseSource:     input("ATTN_RELEASE_SOURCE"),
		RepositoryPath:    input("ATTN_REPOSITORY_PATH"),
	})
}

func patchApp(raw []byte) ([]byte, error) {
	return buildinfo.PatchApp(raw, buildinfo.AppOverride{
		Version:           input("ATTN_VERSION"),
		BuildTime:         input("ATTN_BUILD_TIME"),
		SourceFingerprint: input("ATTN_SOURCE_FINGERPRINT"),
		GitCommit:         input("ATTN_GIT_COMMIT"),
		Instance:          input("ATTN_APP_INSTANCE"),
		WSPort:            input("ATTN_APP_WS_PORT"),
		BundleID:          input("ATTN_APP_BUNDLE_ID"),
	})
}

func stamp(patch func([]byte) ([]byte, error), built, output string) error {
	raw, err := os.ReadFile(built)
	if err != nil {
		return err
	}
	stamped, err := patch(raw)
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
		out, err := sign.CombinedOutput()
		verbose := os.Getenv("V")
		if err != nil || (verbose != "" && verbose != "0") {
			_, _ = os.Stderr.Write(out)
		}
		if err != nil {
			return err
		}
	}
	return os.Rename(pending, output)
}
