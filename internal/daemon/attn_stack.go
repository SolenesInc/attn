package daemon

import (
	"context"
	"fmt"

	"github.com/victorarias/attn/internal/attnskill"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/config"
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

func (d *Daemon) syncAttnStack(on bool) error {
	harnesses := d.harnessIDs()
	if on {
		cfg, err := d.store.GetDelegationPreferences()
		if err != nil {
			return err
		}
		if !cfg.WorkflowSkillEnabled {
			return fmt.Errorf("%s", attnStackNeedsWorkflowSkill)
		}
		harnesses = d.availableDelegationHarnesses()
	}
	paths, attempted, err := attnskill.SyncAttnStack(d.workflowSkillsDirs(harnesses), on)
	switch {
	case err != nil:
		return fmt.Errorf("install the Attn Stack: %w", err)
	case !on:
		return nil
	case !attempted:
		return fmt.Errorf("installing the Attn Stack is disabled for instance %q", config.InstanceLabel())
	case len(paths) == 0:
		return fmt.Errorf("no available harness has a supported skills directory for the Attn Stack")
	}
	return nil
}
