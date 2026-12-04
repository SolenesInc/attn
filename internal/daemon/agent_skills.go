package daemon

import (
	"github.com/victorarias/attn/internal/attnskill"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/setting"
)

func (d *Daemon) ensureAvailableAgentSkills() {
	if synced, kept, err := attnskill.ReplaceRetiredAttnSkillWithPointer(); err != nil {
		d.logf("failed to replace the retired attn skill with its pointer: %v", err)
	} else if !synced {
		d.logf("skipping the retired attn skill's pointer for instance %q", config.InstanceLabel())
	} else {
		for _, skillDir := range kept {
			d.logf("kept the skill at %s: it holds files attn did not install", skillDir)
		}
	}
	if d.enrollmentStatus().IsOutpost() {
		d.followAttnStackSetting()
	}
	d.ensureEnabledWorkflowSkills()
}

func (d *Daemon) ensureEnabledWorkflowSkills() {
	d.ensureEnabledWorkflowSkillsFor(d.availableDelegationHarnesses())
}

func (d *Daemon) availableDelegationHarnesses() []string {
	var harnesses []string
	for _, harness := range d.delegationHarnesses() {
		if harness.Available() {
			harnesses = append(harnesses, harness.ID)
		}
	}
	return harnesses
}

func (d *Daemon) ensureEnabledWorkflowSkillsFor(harnesses []string) {
	d.ensureEnabledWorkflowSkillsIn(d.workflowSkillsDirs(harnesses))
}

func (d *Daemon) ensureEnabledWorkflowSkillsIn(skillsDirs func(homeDir string) ([]string, error)) {
	cfg, err := d.store.GetDelegationPreferences()
	if err != nil || !cfg.WorkflowSkillEnabled {
		return
	}
	synced, err := attnskill.EnsureWorkflowSkillsInstalled(skillsDirs, d.on(setting.AttnStackEnabled))
	d.logUncleanedSkills(synced.Uncleaned)
	if err != nil {
		d.logf("failed to ensure attn-workflow skill: %v", err)
	} else if !synced.Attempted {
		d.logf("skipping user-global attn-workflow skill sync for instance %q", config.InstanceLabel())
	}
}
