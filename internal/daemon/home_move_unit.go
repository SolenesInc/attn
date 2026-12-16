package daemon

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/daemonctl"
)

func (d *Daemon) installHomeUnit(ctx context.Context) error {
	if runtime.GOOS != "linux" {
		return nil
	}
	executable, err := os.Executable()
	if err != nil {
		return err
	}
	path, err := daemonctl.HomeUnitPath()
	if err != nil {
		return err
	}
	env := append(os.Environ(), "ATTN_DATA_DIR="+d.dataRoot)
	if instance := config.Instance(); instance != "" {
		env = append(env, "ATTN_INSTANCE="+instance)
	}
	for _, pair := range d.loginEnv.Latest(ctx) {
		if key, _, _ := strings.Cut(pair, "="); key == "PATH" || key == "SSH_AUTH_SOCK" {
			env = append(env, pair)
		}
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return err
	}
	existed := fileExists(path)
	if err := os.WriteFile(path, []byte(daemonctl.HomeUnitText(executable, env)), 0o600); err != nil {
		return err
	}
	for _, args := range [][]string{{"--user", "daemon-reload"}, {"--user", "enable", daemonctl.HomeUnitName()}} {
		if err := d.runOnThisMachine(ctx, "systemctl", args...); err != nil {
			if !existed {
				_ = os.Remove(path)
			}
			return err
		}
	}
	return nil
}

func (d *Daemon) startHomeUnit(ctx context.Context) error {
	if runtime.GOOS != "linux" {
		return nil
	}
	return d.runOnThisMachine(ctx, "systemctl", "--user", "start", "--no-block", daemonctl.HomeUnitName())
}

func (d *Daemon) keepHomeUnit(ctx context.Context) error {
	if runtime.GOOS != "linux" {
		return nil
	}
	if exec.CommandContext(ctx, "systemctl", "--user", "is-enabled", "--quiet", daemonctl.HomeUnitName()).Run() == nil {
		return nil
	}
	return d.installHomeUnit(ctx)
}

func (d *Daemon) removeHomeUnit(ctx context.Context) error {
	if runtime.GOOS != "linux" {
		return nil
	}
	path, err := daemonctl.HomeUnitPath()
	if err != nil {
		return err
	}
	if _, err := os.Stat(path); errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err := d.runOnThisMachine(ctx, "systemctl", "--user", "disable", daemonctl.HomeUnitName()); err != nil {
		return err
	}
	if err := os.Remove(path); err != nil {
		return err
	}
	return d.runOnThisMachine(ctx, "systemctl", "--user", "daemon-reload")
}
