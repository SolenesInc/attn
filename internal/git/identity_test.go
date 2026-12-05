package git_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/git"
)

func TestParseRemoteNamesTheRepositoryOfEveryOriginForm(t *testing.T) {
	t.Parallel()
	for _, c := range []struct{ remote, want string }{
		{"https://github.com/alacritty/alacritty.git", "github.com/alacritty/alacritty"},
		{"https://github.com/herdrdev/herdr", "github.com/herdrdev/herdr"},
		{"https://github.com/SolenesInc/attn.git", "github.com/solenesinc/attn"},
		{"https://git.deuxfleurs.fr/Deuxfleurs/garage.git", "git.deuxfleurs.fr/deuxfleurs/garage"},
		{"git@github.com:SolenesInc/attn.git", "github.com/solenesinc/attn"},
		{"git@github.com:solenesinc/attn.git", "github.com/solenesinc/attn"},
		{"git@github.com:earendil-works/pi.git", "github.com/earendil-works/pi"},
		{"git@git-ssh.caketroll.cloud:platform/victor-cloud.git", "git-ssh.caketroll.cloud/platform/victor-cloud"},
		{"git@github.com:owner/name", "github.com/owner/name"},
		{"github.com:owner/name.git", "github.com/owner/name"},
		{"ssh://git@github.com/owner/name.git", "github.com/owner/name"},
		{"ssh://git@ghe.corp/owner/name", "ghe.corp/owner/name"},
		{"ssh://git@github.com:2222/owner/name.git", "github.com/owner/name"},
		{"git://github.com/owner/name.git", "github.com/owner/name"},
		{"https://github.com/owner/name/", "github.com/owner/name"},
		{"https://x-access-token:secret@GitHub.com/Owner/Name.git", "github.com/owner/name"},
		{"  https://github.com/owner/name.git\n", "github.com/owner/name"},
		{"https://github.com/owner/my.repo_v2.git", "github.com/owner/my.repo_v2"},
	} {
		got, ok := git.ParseRemote(c.remote)
		if !ok || got.String() != c.want {
			t.Errorf("ParseRemote(%q) = %q, %v; want %q", c.remote, got, ok, c.want)
		}
	}
}

func TestParseRemoteRefusesWhatNamesNoForgeRepository(t *testing.T) {
	t.Parallel()
	for _, remote := range []string{
		"",
		"just-a-name",
		"relative/path/only",
		"/tmp/first/shop",
		"/tmp/first/shop.git",
		"file:///srv/git/team/shop.git",
		"https://github.com/",
		"https://github.com/owner",
		"https://gitlab.example/a/team/shop.git",
		"ai-sandbox:projects/victor/attn-scripted-tiles-live",
		"alice@example.org:shop.git",
		"https://github.com/owner/../name",
		"https:///owner/name",
	} {
		if got, ok := git.ParseRemote(remote); ok {
			t.Errorf("ParseRemote(%q) = %q; want no repository", remote, got)
		}
	}
}

func TestParseRepoArgTakesAnIdentityOrAnOwnerAndName(t *testing.T) {
	t.Parallel()
	for _, c := range []struct {
		arg      string
		identity string
		short    *git.OwnerName
	}{
		{arg: "github.com/SolenesInc/attn", identity: "github.com/solenesinc/attn"},
		{arg: "git-ssh.caketroll.cloud/platform/victor-cloud", identity: "git-ssh.caketroll.cloud/platform/victor-cloud"},
		{arg: "platform/victor-cloud", short: &git.OwnerName{Owner: "platform", Name: "victor-cloud"}},
		{arg: " Acme/Calc ", short: &git.OwnerName{Owner: "acme", Name: "calc"}},
	} {
		got, err := git.ParseRepoArg(c.arg)
		if err != nil {
			t.Errorf("ParseRepoArg(%q) refused: %v", c.arg, err)
			continue
		}
		if got.Identity.String() != c.identity || (got.Short == nil) != (c.short == nil) || got.Short != nil && *got.Short != *c.short {
			t.Errorf("ParseRepoArg(%q) = %+v (short %+v); want identity %q, short %+v", c.arg, got, got.Short, c.identity, c.short)
		}
	}
}

func TestParseRepoArgRefusesABareNameAndAURLNamingWhatToPass(t *testing.T) {
	t.Parallel()
	for _, c := range []struct{ arg, names string }{
		{"attn", "owner/attn"},
		{"https://github.com/acme/calc.git", "github.com/acme/calc"},
		{"git@github.com:Acme/Calc.git", "github.com/acme/calc"},
		{"github.com:acme/calc", "github.com/acme/calc"},
		{"file:///srv/git/calc.git", "host/owner/name or owner/name"},
		{"github.com/acme/calc/extra", "host/owner/name or owner/name"},
		{"github.com/acme/../calc", "host/owner/name or owner/name"},
		{"acme/", "host/owner/name or owner/name"},
		{"/calc", "host/owner/name or owner/name"},
		{"acme/calc tool", "host/owner/name or owner/name"},
		{"", "host/owner/name or owner/name"},
	} {
		got, err := git.ParseRepoArg(c.arg)
		if err == nil {
			t.Errorf("ParseRepoArg(%q) = %+v; want a refusal", c.arg, got)
			continue
		}
		if !strings.Contains(err.Error(), c.names) {
			t.Errorf("ParseRepoArg(%q) refused with %q; want it to name %q", c.arg, err, c.names)
		}
	}
}
