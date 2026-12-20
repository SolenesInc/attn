package daemon_test

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/google/uuid"
	"golang.org/x/crypto/ssh"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func delegateRepository(repo string, checkout *protocol.DelegateCheckout) protocol.DelegateMessage {
	request := delegateCheckoutAt("", checkout)
	request.Repo = protocol.Ptr(repo)
	return request
}

func projectsFolder(t *testing.T, app *testworld.Peer) string {
	t.Helper()
	projects, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	setSetting(t, app, "projects_directory", projects)
	return projects
}

func cloneAt(t *testing.T, path, origin string) string {
	t.Helper()
	if err := os.MkdirAll(path, 0o755); err != nil {
		t.Fatal(err)
	}
	runGit(t, path, "init", "-q", "-b", "main")
	commitFile(t, path, "README.md", filepath.Base(path)+"\n")
	runGit(t, path, "remote", "add", "origin", origin)
	return path
}

func resolveRepository(t *testing.T, app *testworld.Peer, repo string) protocol.RepositoryResolveResultMessage {
	t.Helper()
	id := uuid.NewString()
	return testworld.Request(app, protocol.RepositoryResolveMessage{Cmd: protocol.CmdRepositoryResolve, RequestID: protocol.Ptr(id), Repo: repo, Place: true},
		protocol.EventRepositoryResolveResult, func(m protocol.RepositoryResolveResultMessage) bool { return protocol.Deref(m.RequestID) == id })
}

func TestARepositoryThatCannotBeNamedOrPlacedIsRefusedByName(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "repository_resolver_enabled", "true")
	projects := projectsFolder(t, app)
	shop := cloneAt(t, filepath.Join(projects, "shop"), "git@forge.test:acme/shop.git")
	mirror := cloneAt(t, filepath.Join(projects, "mirrors", "shop"), "https://mirror.test/acme/shop.git")
	taken := cloneAt(t, filepath.Join(projects, "billing"), "git@forge.test:other/billing.git")

	for _, row := range []struct {
		name, repo string
		refusal    []string
	}{
		{name: "a bare name", repo: "shop",
			refusal: []string{"forge.test/acme/shop (", ":" + shop + ")", "mirror.test/acme/shop (", ":" + mirror + ")"}},
		{name: "an owner/name held on two forges", repo: "acme/shop",
			refusal: []string{"forge.test/acme/shop", "mirror.test/acme/shop"}},
		{name: "a landing folder that holds another clone", repo: "forge.test/acme/billing",
			refusal: []string{taken + " is taken: it holds a clone of git@forge.test:other/billing.git"}},
	} {
		result, err := cli.Delegate(delegateRepository(row.repo, reuseMain()))
		if err == nil {
			t.Errorf("%s: delegating = %+v; want it refused", row.name, result)
			continue
		}
		for _, want := range row.refusal {
			if !strings.Contains(err.Error(), want) {
				t.Errorf("%s: the refusal %q does not name %q", row.name, err, want)
			}
		}
	}

	if origin := strings.TrimSpace(runGit(t, taken, "remote", "get-url", "origin")); origin != "git@forge.test:other/billing.git" {
		t.Errorf("the taken folder's clone now has origin %s", origin)
	}
	if sessions, err := cli.Query(""); err != nil || len(sessions) != 0 {
		t.Errorf("refused delegations left sessions %+v, %v", sessions, err)
	}
}

func TestAnOwnerAndNameNamesTheOriginOfACloneThatAlsoHasAMirrorRemote(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	setSetting(t, app, "repository_resolver_enabled", "true")
	shop := cloneAt(t, filepath.Join(projectsFolder(t, app), "shop"), "git@forge.test:acme/shop.git")
	runGit(t, shop, "remote", "add", "mirror", "https://mirror.test/acme/shop.git")

	result := resolveRepository(t, app, "acme/shop")
	if !result.Success || protocol.Deref(result.Identity) != "forge.test/acme/shop" || result.Placement == nil || result.Placement.Path != shop {
		t.Errorf("resolving acme/shop, held as origin forge.test and as a mirror remote = %+v, %q (%s); want forge.test/acme/shop in %s", result.Placement, protocol.Deref(result.Identity), protocol.Deref(result.Error), shop)
	}
}

func TestACloneWhoseOriginIsTheRepositoryIsUsedBeforeAForkCloneThatHoldsItAsUpstream(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	setSetting(t, app, "repository_resolver_enabled", "true")
	projects := projectsFolder(t, app)
	fork := cloneAt(t, filepath.Join(projects, "fork"), "git@forge.test:me/shop.git")
	runGit(t, fork, "remote", "add", "upstream", "git@forge.test:acme/shop.git")
	own := cloneAt(t, filepath.Join(projects, "work", "shop"), "git@forge.test:acme/shop.git")

	result := resolveRepository(t, app, "forge.test/acme/shop")
	if !result.Success || result.Placement == nil || result.Placement.Path != own || !reflect.DeepEqual(result.Placement.Others, []string{fork}) {
		t.Errorf("resolving forge.test/acme/shop, the origin of %s and the upstream of the shorter %s = %+v (%s); want %s, others %s", own, fork, result.Placement, protocol.Deref(result.Error), own, fork)
	}
}

func TestADelegationByRepositoryLandsInTheCloneItsMachineUses(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "repository_resolver_enabled", "true")
	projects := projectsFolder(t, app)
	near := cloneAt(t, filepath.Join(projects, "shop"), "git@forge.test:acme/shop.git")
	far := cloneAt(t, filepath.Join(projects, "work", "shop"), "git@forge.test:acme/shop.git")
	w.SetCodexFolderTrust(near, "trusted")
	w.SetCodexFolderTrust(far, "trusted")

	tie := resolveRepository(t, app, "forge.test/acme/shop")
	if !tie.Success || tie.Placement == nil || tie.Placement.Path != near || !reflect.DeepEqual(tie.Placement.Others, []string{far}) {
		t.Errorf("resolving two clones neither of which was used = %+v (%s); want the shorter path %s, others %s", tie.Placement, protocol.Deref(tie.Error), near, far)
	}

	w.Spawn(app, fakeagent.Codex, far)
	used, err := cli.Delegate(delegateRepository("acme/shop", delegateNewWorktree("feat/used", "main")))
	if err != nil {
		t.Fatalf("delegating once %s was used: %v", far, err)
	}
	if placed := used.Repository; placed == nil || placed.Identity != "forge.test/acme/shop" || placed.Path != far || !reflect.DeepEqual(placed.Others, []string{near}) {
		t.Errorf("the delegation's repository = %+v; want forge.test/acme/shop at the used %s, others %s", placed, far, near)
	}
	if want := filepath.Join(projects, "work", "shop--feat-used"); used.Directory != want {
		t.Errorf("the delegate works in %s; want a worktree of the used clone at %s", used.Directory, want)
	}

	fix := filepath.Join(projects, "shop--fix")
	runGit(t, near, "worktree", "add", "-q", "-b", "fix", fix)
	reused, err := cli.Delegate(delegateRepository("forge.test/acme/shop", &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindReuse, Branch: "fix"}))
	if err != nil {
		t.Fatalf("delegating to reuse the fix checkout: %v", err)
	}
	if reused.Directory != fix || reused.Repository == nil || reused.Repository.Path != fix {
		t.Errorf("reusing branch fix = directory %s, repository %+v; want the checkout %s that has fix checked out", reused.Directory, reused.Repository, fix)
	}
}

func TestRepositoriesReadNamesTheCloneAStartOpensOnEachMachine(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	setSetting(t, app, "repository_resolver_enabled", "true")
	projects := projectsFolder(t, app)
	near := cloneAt(t, filepath.Join(projects, "shop"), "git@forge.test:acme/shop.git")
	used := cloneAt(t, filepath.Join(projects, "work", "shop"), "git@forge.test:acme/shop.git")
	w.SetCodexFolderTrust(used, "trusted")
	w.Spawn(app, fakeagent.Codex, used)

	opens := func(when, want string) {
		t.Helper()
		home := repositoryNamed(t, readRepositories(t, app), routedRepository).Places[0]
		if got := protocol.Deref(home.Opens); got != want {
			t.Errorf("%s: repositories_read says a start here opens %q; want %q", when, got, want)
		}
		if placed := resolveRepository(t, app, routedRepository); placed.Placement == nil || placed.Placement.Path != protocol.Deref(home.Opens) {
			t.Errorf("%s: repository_resolve places shop at %+v; want the clone repositories_read named, %q", when, placed.Placement, protocol.Deref(home.Opens))
		}
	}
	opens("with "+used+" started in", used)

	home := repositoryNamed(t, readRepositories(t, app), routedRepository).Places[0].Machine
	requireChoice(t, app, protocol.RepositoryDefaultCloneMessage{Cmd: protocol.CmdRepositoryDefaultClone, Identity: routedRepository, Machine: home, Path: protocol.Ptr(near)})
	opens("with "+near+" the default clone", near)
}

func TestADelegationByRepositoryIsRefusedBeforeItIsAcceptedWhenItsMachineCannotListRepositories(t *testing.T) {
	inProcess(t, needsScriptedOutpost)
	inBubble(t, func(t *testing.T, w *world) {
		startFarOutpostWith(t, w, nil, bridge.Handlers{
			daemon.BridgeCall: func(_ *bridge.Conn, incoming ssh.NewChannel) {
				bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
					var msg struct{ Cmd string }
					if err := json.Unmarshal(raw, &msg); err != nil {
						return nil, err
					}
					if msg.Cmd == protocol.CmdRepositoryScan {
						return nil, errors.New("the projects disk is not mounted")
					}
					return struct{}{}, nil
				})
			},
		})
		app, cli := w.App(), w.Client()
		setSetting(t, app, "repository_resolver_enabled", "true")
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: outpostAddress.String()})
		testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		})

		for _, repo := range []string{"acme/shop", "forge.test/acme/shop"} {
			request := delegateRepository(repo, reuseMain())
			request.Host = protocol.Ptr("far")
			operation, err := cli.StartDelegation(request)
			if want := "list the repositories on far: the projects disk is not mounted"; err == nil || !strings.HasSuffix(err.Error(), want) {
				t.Errorf("delegating %s to far = operation %+v, %v; want it refused before acceptance with %q", repo, operation, err, want)
			}
		}
	})
}

func TestADelegationNamesItsRepositoryOnlyWithTheResolverOn(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	projects := projectsFolder(t, app)
	shop := cloneAt(t, filepath.Join(projects, "shop"), "git@forge.test:acme/shop.git")
	w.SetCodexFolderTrust(shop, "trusted")

	if result, err := cli.Delegate(delegateRepository("forge.test/acme/shop", reuseMain())); err == nil || !strings.Contains(err.Error(), "repository_resolver_enabled") {
		t.Errorf("delegating by repository with the resolver off = %+v, %v; want a refusal naming repository_resolver_enabled", result, err)
	}
	result, err := cli.Delegate(delegateCheckoutAt(shop, reuseMain()))
	if err != nil || result.Directory != shop || result.Repository != nil {
		t.Errorf("delegating into a folder with the resolver off = %+v, %v; want the delegate in %s and no repository", result, err, shop)
	}
}
