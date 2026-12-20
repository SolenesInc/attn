package daemon

import (
	"github.com/victorarias/attn/internal/foldertrust"
	"github.com/victorarias/attn/internal/setting"
)

func (d *Daemon) workedFolders(profile string) foldertrust.Worked {
	return foldertrust.Worked{
		Directories: d.store.StartedConversationDirectories(profile),
		Origins:     d.store.StartedRepositoryOrigins(profile),
	}
}

func (d *Daemon) trustedRoots(profile string) []string {
	roots := []string{d.setting(setting.ProjectsDirectory)}
	if notebook, err := d.notebookRoot(profile); err == nil {
		roots = append(roots, notebook)
	} else {
		d.logf("folder trust: no Notebook root for profile %s: %v", profile, err)
	}
	return roots
}

func (d *Daemon) userTrustsFolder(profile, dir string, worked foldertrust.Worked) bool {
	return foldertrust.Trusts(dir, d.trustedRoots(profile), worked, func(repository string) string {
		return d.repositoryOrigin(gitTask{Kind: gitTaskSessionIdentity, Lane: gitInteractive}, repository)
	})
}
