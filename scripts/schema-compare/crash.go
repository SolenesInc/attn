package main

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"

	"github.com/victorarias/attn/internal/store"
)

const openInAChild = "-open-in-a-child"

func init() {
	if len(os.Args) == 4 && os.Args[1] == openInAChild {
		runtime.LockOSThread()
		result := openGo(os.Args[2], os.Args[3])
		if result.Error != "" {
			fmt.Fprintln(os.Stderr, result.Error)
			os.Exit(1)
		}
		os.Exit(0)
	}
}

// killed reports whether the killer stopped the command before it ended.
func killed(killer string, at int, command ...string) (bool, error) {
	err := exec.Command(killer, append([]string{fmt.Sprint(at)}, command...)...).Run()
	var exit *exec.ExitError
	if errors.As(err, &exit) {
		if code := exit.ExitCode(); code != 42 && code != 1 {
			return false, fmt.Errorf("%v: %w", command, err)
		} else {
			return code == 42, nil
		}
	}
	return false, err
}

// crashScenarios stops each of Go and Rust on entry of each call that changes a file, up to `points` of them, and leaves
// the folder as it was then for both to open.
func crashScenarios(killer, rust string, points int, fixtures []scenario) ([]scenario, error) {
	self, err := os.Executable()
	if err != nil {
		return nil, err
	}
	var found []scenario
	for _, fixture := range fixtures {
		for _, who := range []string{"go", "rust"} {
			command := func(dir string) []string {
				if who == "go" {
					return []string{self, openInAChild, "upgraded", dir}
				}
				return []string{rust, "upgraded", filepath.Join(dir, store.HomeDBFileName)}
			}
			stops := func(at int) (bool, error) {
				dir, err := os.MkdirTemp("", "attn-schema-crash-")
				if err != nil {
					return false, err
				}
				defer os.RemoveAll(dir)
				if err := fixture.setup(dir); err != nil {
					return false, fmt.Errorf("%s: %w", fixture.name, err)
				}
				return killed(killer, at, command(dir)...)
			}
			total := 0
			for step := 256; step > 0; step /= 2 {
				stopped, err := stops(total + step)
				if err != nil {
					return nil, err
				}
				for stopped {
					total += step
					if stopped, err = stops(total + step); err != nil {
						return nil, err
					}
				}
			}
			stride := max(1, (total+points-1)/points)
			fmt.Printf("%s: %s makes %d calls that change a file, stopped at every %d\n", fixture.name, who, total, stride)
			for at := 1; at <= total; at += stride {
				found = append(found, scenario{
					name: fmt.Sprintf("%s, %s stopped at call %d", fixture.name, who, at),
					setup: then(fixture.setup, func(dir string) error {
						_, err := killed(killer, at, command(dir)...)
						return err
					}),
				})
			}
		}
	}
	return found, nil
}

func crashFixtures() []scenario {
	rows := splitScenarios()[0].setup
	view := func(dir string) error {
		return statements(filepath.Join(dir, store.MirrorDBFileName), "DROP VIEW sessions_with_runtime")
	}
	return []scenario{
		{name: "new folder", setup: func(string) error { return nil }},
		{name: "home.db before the newest SQL migrations", setup: at(store.HomeDBFileName, lastWrittenInGo)},
		{name: "home.db before the split", setup: rows},
		{name: "attn.db to split", setup: then(rows, func(dir string) error {
			return os.Rename(home(dir), filepath.Join(dir, "attn.db"))
		})},
		{name: "attn.db of the last legacy version", setup: at("attn.db", 171)},
		{name: "mirror.db to rebuild", setup: then(current, mirror, view)},
	}
}
