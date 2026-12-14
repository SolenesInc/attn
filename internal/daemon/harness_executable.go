package daemon

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pty"
)

func (d *Daemon) machineAgentExecutable(id harness.ID, configured string) (string, error) {
	return d.machineExecutableOf(id, harness.Terminal, d.factsOrNone(id, harness.Terminal).Executable, configured)
}

func (d *Daemon) machineExecutableOf(id harness.ID, kind harness.Kind, exe harness.Executable, configured string) (string, error) {
	name := strings.TrimSpace(configured)
	if name == "" && d.store != nil {
		name = strings.TrimSpace(d.setting(executableSetting(id, kind)))
	}
	if name == "" && exe.Env != "" {
		env := pty.MergeEnvironment(os.Environ(), d.latestLoginEnv())
		name, _ = pty.LookupEnv(env, exe.Env)
		name = strings.TrimSpace(name)
	}
	if name == "" {
		name = exe.Default
	}
	path, err := d.machineExecutable(name)
	if err == nil || exe.Own == "" {
		return path, err
	}
	own := harness.OwnProgram(d.dataRoot, id, kind, exe)
	if info, statErr := os.Stat(own); statErr == nil && info.Mode().IsRegular() {
		return own, nil
	}
	return path, err
}

func (d *Daemon) machineExecutable(name string) (string, error) {
	name = strings.TrimSpace(name)
	if strings.ContainsRune(name, filepath.Separator) {
		path, err := exec.LookPath(name)
		if err != nil {
			return name, err
		}
		return path, nil
	}
	env := pty.MergeEnvironment(os.Environ(), d.latestLoginEnv())
	if path, ok := pty.ResolveCommandPath(name, env); ok {
		return path, nil
	}
	return name, &exec.Error{Name: name, Err: exec.ErrNotFound}
}
