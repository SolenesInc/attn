package daemon

import (
	"context"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/attnskill"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/setting"
)

const attnStackNeedsWorkflowSkill = "the Attn Stack needs the attn-workflow skill: install it with attn workflow install, or with Install attn-workflow in Settings → Skills"

func (d *Daemon) runWorkflowInstall(ctx context.Context, c command.Caller, a command.WorkflowInstallArgs) (any, error) {
	live, err := d.store.GetDelegationPreferences()
	if err != nil {
		return nil, err
	}
	next := live
	next.WorkflowSkillEnabled = true
	saved, paths, err := d.commitDelegationPreferences(live, next, a.Message, true)
	if err != nil {
		return nil, conflictRefusal(err)
	}
	return delegateRolesChange(saved, paths, a.Render), nil
}

func (d *Daemon) syncAttnStack(on bool) (notice string, err error) {
	harnesses := d.harnessIDs()
	if on {
		cfg, err := d.store.GetDelegationPreferences()
		if err != nil {
			return "", err
		}
		if !cfg.WorkflowSkillEnabled {
			return "", fmt.Errorf("%s", attnStackNeedsWorkflowSkill)
		}
		harnesses = d.availableDelegationHarnesses()
	}
	synced, err := attnskill.SyncAttnStack(d.workflowSkillsDirs(harnesses), on)
	d.logUncleanedSkills(synced.Uncleaned)
	switch {
	case err != nil:
		return "", fmt.Errorf("install the Attn Stack: %w", err)
	case !on:
		return attnStackLeftBehind(synced.Uncleaned), nil
	case !synced.Attempted:
		return "", fmt.Errorf("installing the Attn Stack is disabled for instance %q", config.InstanceLabel())
	case len(synced.Installed) == 0:
		return "", fmt.Errorf("no available harness has a supported skills directory for the Attn Stack")
	}
	return "", nil
}

func (d *Daemon) followAttnStackSetting() {
	var synced attnskill.Sync
	var err error
	if d.on(setting.AttnStackEnabled) {
		synced, err = attnskill.EnsureWorkflowSkillsInstalled(d.workflowSkillsDirs(d.availableDelegationHarnesses()), true)
	} else {
		synced, err = attnskill.SyncAttnStack(d.workflowSkillsDirs(d.harnessIDs()), false)
	}
	d.logUncleanedSkills(synced.Uncleaned)
	if err != nil {
		d.logf("follow the Attn Stack setting: %v", err)
	}
}

func attnStackLeftBehind(uncleaned []attnskill.Uncleaned) string {
	if len(uncleaned) == 0 {
		return ""
	}
	folders := make([]string, len(uncleaned))
	for i, left := range uncleaned {
		folders[i] = fmt.Sprintf("%s (%v)", left.Dir, left.Err)
	}
	return "The Attn Stack is off, but attn could not remove its skills from " + strings.Join(folders, ", ") + ". Once attn can reach the folder, turn the Attn Stack off again to remove them: attn settings set attn_stack_enabled false."
}

func (d *Daemon) logUncleanedSkills(uncleaned []attnskill.Uncleaned) {
	for _, left := range uncleaned {
		d.logf("could not remove the Attn Stack's skills from %s: %v", left.Dir, left.Err)
	}
}
