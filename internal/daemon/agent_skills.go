package daemon

import (
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/attnskill"
	"github.com/victorarias/attn/internal/config"
	harnessapi "github.com/victorarias/attn/internal/harness"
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
	d.ensurePluginSkills()
}

func (d *Daemon) ensurePluginSkills() {
	if strings.TrimSpace(d.dataRoot) == "" {
		return
	}
	if synced, err := attnskill.SyncPluginSkills(d.dataRoot, d.workflowSkillsDirs(d.availableSkillHarnesses()), d.enabledPluginSkills()); err != nil {
		d.logf("failed to sync plugin skills: %v", err)
	} else if !synced {
		d.logf("skipping user-global plugin skill sync for instance %q", config.InstanceLabel())
	}
}

func (d *Daemon) availableSkillHarnesses() []string {
	d.latestLoginEnv()
	var harnesses []string
	for _, h := range d.harnesses() {
		if h.SkillDirs != nil && d.installedAndOffered(h) {
			harnesses = append(harnesses, h.ID)
		}
	}
	slices.Sort(harnesses)
	return harnesses
}

// installedAndOffered reports whether an adapter of h is offered and not missing on this machine.
func (d *Daemon) installedAndOffered(h harnessapi.Harness) bool {
	for _, a := range h.Adapters() {
		if health := a.Health(d.life.Context()); health.Offered && health.Installation != harnessapi.Missing {
			return true
		}
	}
	return false
}

func (d *Daemon) ensureEnabledWorkflowSkills() {
	d.ensureEnabledWorkflowSkillsFor(d.availableDelegationHarnesses())
}

func (d *Daemon) availableDelegationHarnesses() []string {
	var harnesses []string
	for _, harness := range d.delegationHarnesses() {
		if harness.Adapter(d.newSessionKind(harness.ID)).Available() {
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
