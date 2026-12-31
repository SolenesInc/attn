package daemon_test

import (
	"context"
	"encoding/json"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const routedRepository = "forge.test/acme/shop"

// routedOutpost is an outpost machine as the home sees it over the bridge: the vitals it reports and the clones its
// scan lists.
type routedOutpost struct {
	far       *farOutpost
	id        string
	cores     atomic.Int32
	strained  atomic.Bool
	stalled   atomic.Bool
	scanLate  atomic.Bool
	scanHeld  atomic.Pointer[scanHold]
	scans     atomic.Int32
	hasClaude atomic.Bool
	harnesses atomic.Pointer[[]protocol.Harness]
	clones    atomic.Pointer[[]protocol.RepositoryCheckout]
	catalogs  chan protocol.AgentCatalogMessage
}

func startRoutedOutpost(t *testing.T, w *world, app *testworld.Peer, reachable bool) *routedOutpost {
	t.Helper()
	o := &routedOutpost{catalogs: make(chan protocol.AgentCatalogMessage, 16)}
	o.cores.Store(4)
	o.clones.Store(&[]protocol.RepositoryCheckout{})
	o.far = startFarOutpostWith(t, w, nil, bridge.Handlers{
		daemon.BridgeCall: func(_ *bridge.Conn, incoming bridge.NewChannel) {
			go bridge.Answer(incoming, func(ctx context.Context, raw []byte) (any, error) {
				var msg struct{ Cmd string }
				if err := json.Unmarshal(raw, &msg); err != nil {
					return nil, err
				}
				if o.stalled.Load() {
					<-ctx.Done()
					return nil, ctx.Err()
				}
				switch msg.Cmd {
				case protocol.CmdMachineVitals:
					memory := 0.0
					if o.strained.Load() {
						memory = 31
					}
					return protocol.MachineVitals{
						Capacity:        protocol.MachineCapacity{Cores: int(o.cores.Load()), Memory: 64_000_000_000, Os: "linux", Arch: "amd64"},
						MemoryAvailable: 32_000_000_000,
						Pressure:        protocol.MachinePressure{Memory: protocol.Ptr(memory), Io: protocol.Ptr(0.0)},
						Disks:           []protocol.MachineDisk{},
					}, nil
				case protocol.CmdAgentCatalog:
					var asked protocol.AgentCatalogMessage
					if err := json.Unmarshal(raw, &asked); err != nil {
						return nil, err
					}
					select {
					case o.catalogs <- asked:
					default:
					}
					harnesses := []protocol.Harness{}
					if custom := o.harnesses.Load(); custom != nil {
						harnesses = append(harnesses, *custom...)
					}
					if o.hasClaude.Load() {
						harnesses = append(harnesses, protocol.Harness{ID: "claude", Name: "Claude Code", Terminal: &protocol.HarnessAdapter{Offered: true, Installation: protocol.HarnessInstallationInstalled}})
					}
					return protocol.AgentCatalogResult{Machine: "far", Harnesses: harnesses}, nil
				case protocol.CmdRepositoryScan:
					o.scans.Add(1)
					if hold := o.scanHeld.Load(); hold != nil {
						hold.entered <- struct{}{}
						select {
						case <-hold.released:
						case <-ctx.Done():
							return nil, ctx.Err()
						}
					}
					if o.scanLate.Load() {
						<-ctx.Done()
						return nil, ctx.Err()
					}
					return protocol.RepositoryScan{ProjectsDirectory: "/far/projects", Checkouts: *o.clones.Load()}, nil
				}
				return struct{}{}, nil
			})
		},
	})
	if !reachable {
		o.far.refuse()
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		o.id = testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) == 1 }).Outposts[0].ID
		return o
	}
	recovered := w.PassesOf(pausepoint.OutpostRecoveryApplied)
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
	o.id = testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
	}).Outposts[0].ID
	<-recovered
	return o
}

type scanHold struct {
	entered  chan struct{}
	released chan struct{}
}

// holdScans holds far's next repository scan until release, and tells entered once far has begun it.
func (o *routedOutpost) holdScans() (entered <-chan struct{}, release func()) {
	hold := &scanHold{entered: make(chan struct{}, 1), released: make(chan struct{})}
	o.scanHeld.Store(hold)
	return hold.entered, func() { close(hold.released) }
}

// machineAnswered is the point the home passes once machine's answer of kind is in hand: "here" names the home.
func machineAnswered(kind, machine string) string {
	return pausepoint.MachineAnswered + ":" + kind + ":" + machine
}

// routedAnswers tells each answer a routed start waits on: the home's vitals and clones, and far's vitals when far
// answers them.
func routedAnswers(w *world, o *routedOutpost, farVitals bool) func() {
	names := []string{machineAnswered("machineVitals", "here"), machineAnswered("repositoryScan", "here")}
	if farVitals {
		names = append(names, machineAnswered("machineVitals", o.id))
	}
	answers := make([]<-chan struct{}, len(names))
	for i, name := range names {
		answers[i] = w.PassesOf(name)
	}
	return func() {
		w.T.Helper()
		for i, answered := range answers {
			select {
			case <-answered:
			case <-time.After(fakeagent.HangGuard):
				w.T.Fatalf("the home did not pass %s within %s", names[i], fakeagent.HangGuard)
			}
		}
	}
}

func (o *routedOutpost) holds(path string) {
	o.clones.Store(&[]protocol.RepositoryCheckout{{Path: path, Origin: "git@forge.test:acme/shop.git", Branch: "main"}})
}

func (o *routedOutpost) offers(harnesses ...protocol.Harness) {
	copied := append([]protocol.Harness(nil), harnesses...)
	o.harnesses.Store(&copied)
}

func routedStart(app *testworld.Peer, repository string, host string) protocol.SpawnSessionMessage {
	msg := protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(uuid.NewString()), Agent: protocol.AgentShellValue,
		ProfileID: protocol.ProfileID(app.SelectedProfile()), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30, Repository: protocol.Ptr(repository),
	}
	if host != "" {
		msg.Host = protocol.Ptr(host)
	}
	return msg
}

// startedOn starts a session in repository with no machine and answers the id of the machine its session was stored
// on: "home" or the outpost's id.
func startedOn(t *testing.T, app *testworld.Peer, repository string) string {
	t.Helper()
	return startedOnWith(t, app, routedStart(app, repository, ""))
}

func startedOnWith(t *testing.T, app *testworld.Peer, msg protocol.SpawnSessionMessage) string {
	t.Helper()
	app.Send(msg)
	return storedOn(t, app, msg)
}

func storedOn(t *testing.T, app *testworld.Peer, msg protocol.SpawnSessionMessage) string {
	t.Helper()
	session := testworld.AwaitSession(app, string(msg.ID), func(protocol.Session) bool { return true })
	testworld.AwaitSession(app, string(msg.ID), func(s protocol.Session) bool {
		return s.Launch == nil || strings.Contains(launchShape(s.Launch), "failed")
	})
	if host := protocol.Deref(session.Host); host != "" {
		return host
	}
	return "home"
}

func TestARoutedStartGoesToTheLeastBusyMachineThatCanTakeIt(t *testing.T) {
	for _, c := range []struct {
		name         string
		launchAtHome bool
		reachable    bool
		pastDeadline bool
		farVitals    bool
		outpost      func(t *testing.T, w *world, o *routedOutpost)
		want         string
	}{
		{name: "a tie goes to the machine that holds a clone", reachable: true,
			outpost: func(_ *testing.T, _ *world, o *routedOutpost) { o.holds("/far/projects/shop") }, want: "far"},
		{name: "a tie with no clone goes to the home", reachable: true, want: "home"},
		{name: "a start still launching counts as an agent on its machine", launchAtHome: true, reachable: true, want: "far"},
		{name: "agents count per core", launchAtHome: true, reachable: true, outpost: func(t *testing.T, w *world, o *routedOutpost) {
			o.cores.Store(10_000)
			for _, id := range []string{"far-one", "far-two"} {
				if err := w.InjectSessionOn(o.id, id, id, "/far/projects/other", "codex"); err != nil {
					t.Fatal(err)
				}
			}
		}, want: "far"},
		{name: "a strained machine is left out", launchAtHome: true, reachable: true,
			outpost: func(_ *testing.T, _ *world, o *routedOutpost) { o.strained.Store(true) }, want: "home"},
		{name: "a machine that has not answered by the deadline is left out", launchAtHome: true, reachable: true, pastDeadline: true,
			outpost: func(_ *testing.T, _ *world, o *routedOutpost) { o.stalled.Store(true) }, want: "home"},
		{name: "a machine whose clones have not answered by the deadline is left out", launchAtHome: true, reachable: true, pastDeadline: true, farVitals: true,
			outpost: func(_ *testing.T, _ *world, o *routedOutpost) { o.scanLate.Store(true) }, want: "home"},
		{name: "a machine out of reach is left out", launchAtHome: true, want: "home"},
	} {
		t.Run(c.name, func(t *testing.T) {
			inWorld(t, func(t *testing.T, w *world) {
				app := w.App()
				projectsFolder(t, app)
				o := startRoutedOutpost(t, w, app, c.reachable)
				answered := func() {}
				if c.pastDeadline {
					answered = routedAnswers(w, o, c.farVitals)
				}
				if c.launchAtHome {
					launching := w.PauseAt(pausepoint.LaunchStepRunning)
					first := routedStart(app, routedRepository, "")
					app.Send(first)
					launching.Await()
					defer func() {
						launching.Release()
						testworld.AwaitSession(app, string(first.ID), func(s protocol.Session) bool { return strings.Contains(launchShape(s.Launch), "failed") })
					}()
					if host := protocol.Deref(testworld.AwaitSession(app, string(first.ID), func(protocol.Session) bool { return true }).Host); host != "" {
						t.Fatalf("the first start went to %s; want the home, the tie-break with no clone", host)
					}
					answered()
				}
				if c.outpost != nil {
					c.outpost(t, w, o)
				}
				start := routedStart(app, routedRepository, "")
				app.Send(start)
				if c.pastDeadline {
					answered()
					w.advance(daemon.RoutedPickWithin)
				}
				got := storedOn(t, app, start)
				if got == o.id {
					got = "far"
				}
				if got != c.want {
					t.Errorf("a start of %s with no machine went to %s; want %s", routedRepository, got, c.want)
				}
			})
		})
	}
}

func TestAnAppThatConnectsOnceARoutedStartIsStoredSeesItLaunching(t *testing.T) {
	inWorldHeldAt(t, []string{pausepoint.LaunchSessionStored}, func(t *testing.T, w *world, held map[string]*testworld.Pause) {
		app := w.App()
		projectsFolder(t, app)
		start := routedStart(app, routedRepository, "")
		app.Send(start)
		stored := held[pausepoint.LaunchSessionStored]
		stored.Await()
		shown := false
		for _, s := range w.App().Initial.Sessions {
			if s.ID != start.ID {
				continue
			}
			shown = true
			if s.Launch == nil {
				t.Errorf("an app that connected once the start of %s was stored saw it launched as %q in %q; want it launching", routedRepository, s.Label, s.Directory)
			}
		}
		if !shown {
			t.Errorf("an app that connected once the start of %s was stored did not see it", routedRepository)
		}
		stored.Release()
		testworld.AwaitSession(app, string(start.ID), func(s protocol.Session) bool {
			return s.Launch == nil || strings.Contains(launchShape(s.Launch), "failed")
		})
	})
}

func TestARoutedStartOfAnAgentGoesOnlyToAMachineThatOffersIt(t *testing.T) {
	for _, c := range []struct {
		name   string
		farHas bool
		want   string
	}{
		{name: "the machine that holds a clone is left out when it lacks the agent", want: "home"},
		{name: "the machine that holds a clone keeps the tie-break when it has the agent", farHas: true, want: "far"},
	} {
		t.Run(c.name, func(t *testing.T) {
			inPreparedWorld(t, prepareWorld(t, fakeagent.Claude), func(t *testing.T, w *world) {
				app := w.App()
				projectsFolder(t, app)
				o := startRoutedOutpost(t, w, app, true)
				o.holds("/far/projects/shop")
				o.hasClaude.Store(c.farHas)
				msg := routedStart(app, routedRepository, "")
				msg.Agent = string(fakeagent.Claude)
				got := startedOnWith(t, app, msg)
				if got == o.id {
					got = "far"
				}
				if got != c.want {
					t.Errorf("a start of claude in %s with no machine went to %s; want %s", routedRepository, got, c.want)
				}
			})
		})
	}
}

func TestAPinnedRepositoryStartsOnItsMachineWhileItIsTheBusiest(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app := w.App()
		projectsFolder(t, app)
		o := startRoutedOutpost(t, w, app, true)
		o.holds("/far/projects/shop")
		o.strained.Store(true)
		for _, id := range []string{"far-one", "far-two"} {
			if err := w.InjectSessionOn(o.id, id, id, "/far/projects/other", "codex"); err != nil {
				t.Fatal(err)
			}
		}
		if got := startedOn(t, app, routedRepository); got != "home" {
			t.Fatalf("before the pin, a start went to %s; want the idle home", got)
		}
		requireChoice(t, app, protocol.RepositoryPinMessage{Cmd: protocol.CmdRepositoryPin, Identity: routedRepository, Machine: protocol.Ptr("far")})
		if got := startedOn(t, app, routedRepository); got != o.id {
			t.Errorf("a start of a repository pinned to far went to %s; want far, though it is strained and the busiest", got)
		}

		requireChoice(t, app, protocol.RepositoryPinMessage{Cmd: protocol.CmdRepositoryPin, Identity: routedRepository})
		if got := startedOn(t, app, routedRepository); got != "home" {
			t.Errorf("once unpinned, a start went to %s; want the home again", got)
		}
	})
}

func TestARetriedDelegationOfAPinnedRepositoryAnswersItsFirstOperation(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		projectsFolder(t, app)
		o := startRoutedOutpost(t, w, app, true)
		o.holds("/far/projects/shop")
		requireChoice(t, app, protocol.RepositoryPinMessage{Cmd: protocol.CmdRepositoryPin, Identity: routedRepository, Machine: protocol.Ptr("far")})
		request := delegateRepository("acme/shop", reuseMain())
		request.RequestID = "pinned-retry"
		accepted, err := cli.StartDelegation(request)
		if err != nil {
			t.Fatalf("delegating the pinned repository: %v", err)
		}
		if retried, err := cli.StartDelegation(request); err != nil || retried.OperationID != accepted.OperationID {
			t.Errorf("retrying the same request = %+v, %v; want the first operation %s", retried, err, accepted.OperationID)
		}
	})
}

func TestADelegationByOwnerAndNameFollowsOnlyThePinOfTheRepositoryItResolvesTo(t *testing.T) {
	inWorldHeldAt(t, []string{pausepoint.LaunchStepRunning, pausepoint.LaunchCloseWaiting}, func(t *testing.T, w *world, held map[string]*testworld.Pause) {
		app, cli := w.App(), w.Client()
		projects := projectsFolder(t, app)
		shop := cloneAt(t, filepath.Join(projects, "shop"), "https://other.test/acme/shop.git")
		startRoutedOutpost(t, w, app, true)
		requireChoice(t, app, protocol.RepositoryPinMessage{Cmd: protocol.CmdRepositoryPin, Identity: routedRepository, Machine: protocol.Ptr("far")})

		operation, err := cli.StartDelegation(delegateRepository("acme/shop", reuseMain()))
		if err != nil {
			t.Fatalf("delegating acme/shop: %v", err)
		}
		held[pausepoint.LaunchStepRunning].Await()
		delegate := testworld.AwaitSession(app, string(operation.SessionID), func(s protocol.Session) bool { return s.Directory != "" })
		if delegate.Host != nil || string(delegate.Directory) != shop {
			t.Errorf("delegating acme/shop, held only as other.test/acme/shop at the home while forge.test/acme/shop is pinned to far, placed the delegate in %s on %q; want the home's clone %s", delegate.Directory, protocol.Deref(delegate.Host), shop)
		}
		app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: operation.SessionID})
		held[pausepoint.LaunchCloseWaiting].Await()
		held[pausepoint.LaunchCloseWaiting].Release()
		held[pausepoint.LaunchStepRunning].Release()
		testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return m.Session.ID == operation.SessionID })
	})
}

func TestADelegationOfAFullIdentityPinnedToTheHomeGoesThereWhileTheCallersMachineStalls(t *testing.T) {
	inWorldHeldAt(t, []string{pausepoint.LaunchStepRunning, pausepoint.LaunchCloseWaiting}, func(t *testing.T, w *world, held map[string]*testworld.Pause) {
		app, cli := w.App(), w.Client()
		shop := cloneAt(t, filepath.Join(projectsFolder(t, app), "shop"), "https://forge.test/acme/shop.git")
		o := startRoutedOutpost(t, w, app, true)
		w.settle()
		if err := w.InjectSessionOn(o.id, "far-caller", "far-caller", "/far/projects/shop", "codex"); err != nil {
			t.Fatal(err)
		}
		requireChoice(t, app, protocol.RepositoryPinMessage{Cmd: protocol.CmdRepositoryPin, Identity: routedRepository, Machine: protocol.Ptr("home")})
		o.scanLate.Store(true)

		request := delegateRepository(routedRepository, reuseMain())
		request.SourceSessionID = protocol.Ptr(protocol.SessionID("far-caller"))
		operation, err := cli.StartDelegation(request)
		if err != nil {
			t.Fatalf("an agent on far delegating %s, pinned to the home, while far's clones do not answer: %v", routedRepository, err)
		}
		held[pausepoint.LaunchStepRunning].Await()
		delegate := testworld.AwaitSession(app, string(operation.SessionID), func(s protocol.Session) bool { return s.Directory != "" })
		if delegate.Host != nil || string(delegate.Directory) != shop {
			t.Errorf("the delegation of %s pinned to the home started in %s on %q; want the home's clone %s", routedRepository, delegate.Directory, protocol.Deref(delegate.Host), shop)
		}
		app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: operation.SessionID})
		held[pausepoint.LaunchCloseWaiting].Await()
		held[pausepoint.LaunchCloseWaiting].Release()
		held[pausepoint.LaunchStepRunning].Release()
		testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return m.Session.ID == operation.SessionID })
	})
}

func requireChoice[M any](t *testing.T, app *testworld.Peer, msg M) {
	t.Helper()
	id := uuid.NewString()
	switch m := any(&msg).(type) {
	case *protocol.RepositoryPinMessage:
		m.RequestID = id
	case *protocol.RepositoryDefaultCloneMessage:
		m.RequestID = id
	}
	result := testworld.Request(app, msg, protocol.EventRepositoryChoiceResult, func(r protocol.RepositoryChoiceResultMessage) bool { return r.RequestID == id })
	if !result.Success {
		t.Fatalf("%+v was refused: %s", msg, protocol.Deref(result.Error))
	}
}

func readRepositories(t *testing.T, app *testworld.Peer) []protocol.Repository {
	t.Helper()
	return readRepositoriesWaiting(t, app, false).Repositories
}

func readRepositoriesWaiting(t *testing.T, app *testworld.Peer, wait bool) protocol.RepositoriesReadResultMessage {
	t.Helper()
	return sendRepositoriesRead(app, wait)(t)
}

// sendRepositoriesRead sends a repositories_read and answers a function that awaits its result.
func sendRepositoriesRead(app *testworld.Peer, wait bool) func(t *testing.T) protocol.RepositoriesReadResultMessage {
	id := uuid.NewString()
	app.Send(protocol.RepositoriesReadMessage{Cmd: protocol.CmdRepositoriesRead, RequestID: id, Wait: protocol.Ptr(wait)})
	return func(t *testing.T) protocol.RepositoriesReadResultMessage {
		t.Helper()
		result := testworld.Await(app, protocol.EventRepositoriesReadResult, func(r protocol.RepositoriesReadResultMessage) bool { return r.RequestID == id })
		if !result.Success {
			t.Fatalf("repositories_read failed: %s", protocol.Deref(result.Error))
		}
		return result
	}
}

func repositoryNamed(t *testing.T, repositories []protocol.Repository, identity string) protocol.Repository {
	t.Helper()
	for _, repository := range repositories {
		if repository.Identity == identity {
			return repository
		}
	}
	t.Fatalf("repositories_read lists %+v, with no %s", repositories, identity)
	return protocol.Repository{}
}

func placeOn(repository protocol.Repository, machine string) protocol.RepositoryPlace {
	for _, place := range repository.Places {
		if place.Machine == machine {
			return place
		}
	}
	return protocol.RepositoryPlace{}
}

func TestRepositoriesReadListsEachRepositoryOnceWithEveryMachineAsAPlace(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app := w.App()
		projects := projectsFolder(t, app)
		shop := cloneAt(t, filepath.Join(projects, "shop"), "git@forge.test:acme/shop.git")
		fix := filepath.Join(projects, "shop--fix")
		runGit(t, shop, "worktree", "add", "-q", "-b", "fix", fix)
		cloneAt(t, filepath.Join(projects, "billing"), "https://forge.test/acme/billing.git")
		o := startRoutedOutpost(t, w, app, true)
		o.holds("/far/projects/shop")

		repositories := readRepositories(t, app)
		if len(repositories) != 2 {
			t.Fatalf("repositories_read = %+v; want shop and billing once each", repositories)
		}
		listed := repositoryNamed(t, repositories, routedRepository)
		if listed.Name != "shop" || len(listed.Places) != 2 || listed.Places[0].Reach != protocol.MachineReachHere {
			t.Fatalf("shop = %+v; want two places, the home first", listed)
		}
		if home := listed.Places[0]; len(home.Checkouts) != 2 || home.Checkouts[0].Path != shop || home.Checkouts[1].Path != fix || protocol.Deref(home.Checkouts[1].MainRepo) != shop {
			t.Errorf("shop at the home = %+v; want the clone %s and its worktree %s", home.Checkouts, shop, fix)
		}
		if far := placeOn(listed, o.id); len(far.Checkouts) != 1 || far.Checkouts[0].Path != "/far/projects/shop" || far.Unanswered != nil {
			t.Errorf("shop on far = %+v; want its one clone", far)
		}
		if far := placeOn(repositoryNamed(t, repositories, "forge.test/acme/billing"), o.id); len(far.Checkouts) != 0 || far.Unanswered != nil {
			t.Errorf("billing on far = %+v; want a place with no clone, where it can be cloned", far)
		}
	})
}

func TestRepositoriesReadLeavesTheClonesOfAMachineThatDoesNotAnswerUnknown(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app := w.App()
		projects := projectsFolder(t, app)
		cloneAt(t, filepath.Join(projects, "shop"), "git@forge.test:acme/shop.git")
		o := startRoutedOutpost(t, w, app, true)
		o.holds("/far/projects/shop")
		o.stalled.Store(true)
		homeListed := w.PassesOf(machineAnswered("repositoryScan", "here"))
		read := sendRepositoriesRead(app, false)
		<-homeListed
		w.advance(daemon.RoutedPickWithin)
		if far := placeOn(repositoryNamed(t, read(t).Repositories, routedRepository), o.id); far.Unanswered == nil || len(far.Checkouts) != 0 {
			t.Errorf("shop on a far that does not answer = %+v; want its clones unknown, with why", far)
		}
	})
}

func TestAMachineThatListsItsClonesLateIsNamedThenItsRepositoriesArriveWithoutASecondScan(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app := w.App()
		cloneAt(t, filepath.Join(projectsFolder(t, app), "shop"), "git@forge.test:acme/shop.git")
		endEachWindow(w, machinevitals.WindowTimer)
		o := startRoutedOutpost(t, w, app, true)
		o.holds("/far/projects/shop")
		farListing, farListed := o.holdScans()
		homeListed := w.PassesOf(machineAnswered("repositoryScan", "here"))

		read := sendRepositoriesRead(app, false)
		<-homeListed
		<-farListing
		w.advance(daemon.RoutedPickWithin)
		first := read(t)
		if !slices.Equal(first.Listing, []string{"far"}) {
			t.Errorf("repositories_read after 1 s names %v as still listing; want far, whose scan takes 3 s", first.Listing)
		}
		for _, r := range first.Repositories {
			if far := placeOn(r, o.id); protocol.Deref(far.Unanswered) != "still listing its clones" {
				t.Errorf("%s on far after 1 s = %+v (%s); want its clones unknown while far is still listing them", r.Identity, far, protocol.Deref(far.Unanswered))
			}
		}

		joined := w.PassesOf(pausepoint.SharedCallJoined + ":repositoryScan")
		read = sendRepositoriesRead(app, true)
		<-joined
		w.advance(3*time.Second - daemon.RoutedPickWithin)
		farListed()
		late := read(t)
		if len(late.Listing) != 0 {
			t.Errorf("repositories_read with wait names %v as still listing; want none", late.Listing)
		}
		if far := placeOn(repositoryNamed(t, late.Repositories, routedRepository), o.id); len(far.Checkouts) != 1 || far.Unanswered != nil {
			t.Errorf("shop on far once far answered = %+v; want its one clone", far)
		}
		if got := o.scans.Load(); got != 1 {
			t.Errorf("far was asked to scan %d times; want once, the read with wait joining the scan already running", got)
		}

		id := uuid.NewString()
		machines := testworld.Request(app, protocol.MachinesReadMessage{Cmd: protocol.CmdMachinesRead, RequestID: id},
			protocol.EventMachinesReadResult, func(m protocol.MachinesReadResultMessage) bool { return m.RequestID == id })
		for _, m := range machines.Machines {
			want := protocol.MachineClones{Count: 1, TookMs: 3000, Slow: true}
			if m.ID != o.id {
				continue
			}
			if m.Clones == nil || *m.Clones != want {
				t.Errorf("far's reading lists clones %+v; want %+v", m.Clones, want)
			}
		}
	})
}

func TestAPinAndADefaultCloneAreKeptUntilClearedOrTheirMachineIsForgotten(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app := w.App()
		projects := projectsFolder(t, app)
		shop := cloneAt(t, filepath.Join(projects, "shop"), "git@forge.test:acme/shop.git")
		o := startRoutedOutpost(t, w, app, true)
		o.holds("/far/projects/shop")
		requireChoice(t, app, protocol.RepositoryPinMessage{Cmd: protocol.CmdRepositoryPin, Identity: routedRepository, Machine: protocol.Ptr("far")})
		requireChoice(t, app, protocol.RepositoryDefaultCloneMessage{Cmd: protocol.CmdRepositoryDefaultClone, Identity: routedRepository, Machine: "far", Path: protocol.Ptr("/far/projects/shop")})
		requireChoice(t, app, protocol.RepositoryDefaultCloneMessage{Cmd: protocol.CmdRepositoryDefaultClone, Identity: routedRepository, Machine: "home", Path: protocol.Ptr(shop)})
		requireChoice(t, app, protocol.RepositoryPinMessage{Cmd: protocol.CmdRepositoryPin, Identity: routedRepository, Machine: protocol.Ptr("far")})

		chosen := func(when string, pinned bool, farDefault string) {
			t.Helper()
			listed := repositoryNamed(t, readRepositories(t, app), routedRepository)
			if got := protocol.Deref(listed.PinnedTo); (got == o.id) != pinned || (got != "" && got != o.id) {
				t.Errorf("%s: shop is pinned to %q; want pinned to far: %v", when, got, pinned)
			}
			if got := protocol.Deref(placeOn(listed, o.id).DefaultClone); got != farDefault {
				t.Errorf("%s: shop's default clone on far = %q; want %q", when, got, farDefault)
			}
		}
		chosen("once set", true, "/far/projects/shop")

		w.restart()
		app = w.App()
		chosen("after a restart", true, "/far/projects/shop")

		requireChoice(t, app, protocol.RepositoryDefaultCloneMessage{Cmd: protocol.CmdRepositoryDefaultClone, Identity: routedRepository, Machine: "far"})
		chosen("with the default cleared", true, "")
		requireChoice(t, app, protocol.RepositoryDefaultCloneMessage{Cmd: protocol.CmdRepositoryDefaultClone, Identity: routedRepository, Machine: "far", Path: protocol.Ptr("/far/projects/shop")})

		app.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: o.id})
		testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) == 0 })
		listed := repositoryNamed(t, readRepositories(t, app), routedRepository)
		if listed.PinnedTo != nil || len(listed.Places) != 1 || protocol.Deref(listed.Places[0].DefaultClone) != shop {
			t.Errorf("after the home forgot far, shop = %+v; want no pin and only the home's default clone %s", listed, shop)
		}
	})
}

func TestARoutedStartWithAWorktreeUsesAndListsTheForkCloneThatHoldsTheRepositoryAsUpstream(t *testing.T) {
	forge := t.TempDir()
	for _, bare := range []string{"acme/shop.git", "me/shop.git"} {
		runGit(t, "", "init", "-q", "--bare", "-b", "main", filepath.Join(forge, filepath.FromSlash(bare)))
	}
	t.Setenv("GIT_CONFIG_COUNT", "1")
	t.Setenv("GIT_CONFIG_KEY_0", "url.file://"+forge+"/.insteadOf")
	t.Setenv("GIT_CONFIG_VALUE_0", "https://forge.test/")
	w := newWorld(t)
	app := w.App()
	projects := projectsFolder(t, app)
	fork := cloneAt(t, filepath.Join(projects, "shop"), "https://forge.test/me/shop.git")
	runGit(t, fork, "remote", "add", "upstream", "https://forge.test/acme/shop.git")
	runGit(t, fork, "push", "-q", "origin", "main")
	feature := commitFile(t, fork, "feature.txt", "feature\n")
	runGit(t, fork, "push", "-q", "origin", "HEAD:feature")
	runGit(t, fork, "reset", "-q", "--hard", "HEAD~1")

	msg := routedStart(app, routedRepository, "")
	msg.Worktree = &protocol.LaunchWorktree{Branch: "origin/feature", Existing: protocol.Ptr(true)}
	app.Send(msg)
	if result := awaitSpawnResult(app, string(msg.ID)); !result.Success {
		t.Fatalf("starting %s on its pull request's branch, in the clone of its fork that holds it as upstream = success %v, %q; want the fork's clone used", routedRepository, result.Success, protocol.Deref(result.Error))
	}
	if got := strings.TrimSpace(runGit(t, filepath.Join(projects, "shop--feature"), "rev-parse", "HEAD")); got != feature {
		t.Errorf("the worktree is at %s; want origin/feature's %s", got, feature)
	}
	upstream := repositoryNamed(t, readRepositories(t, app), routedRepository)
	if !slices.ContainsFunc(upstream.Places, func(p protocol.RepositoryPlace) bool {
		return slices.ContainsFunc(p.Checkouts, func(c protocol.RepositoryCheckout) bool { return c.Path == fork })
	}) {
		t.Errorf("repositories_read lists %+v for %s; want the fork's clone %s among its checkouts", upstream.Places, routedRepository, fork)
	}
}

func TestARoutedStartWithAWorktreeClonesTheMissingRepositoryThenChecksOutTheBranchFetchingItFirst(t *testing.T) {
	forge := t.TempDir()
	origin := filepath.Join(forge, "acme", "shop.git")
	runGit(t, "", "init", "-q", "--bare", "-b", "main", origin)
	pusher := cloneAt(t, filepath.Join(t.TempDir(), "pusher"), origin)
	runGit(t, pusher, "push", "-q", "origin", "main")
	feature := commitFile(t, pusher, "feature.txt", "feature\n")
	runGit(t, pusher, "push", "-q", "origin", "HEAD:feature")
	w := &world{World: prepareWorld(t)}
	w.Vars = append(w.Vars, "GIT_CONFIG_COUNT=1", "GIT_CONFIG_KEY_0=url.file://"+forge+"/.insteadOf", "GIT_CONFIG_VALUE_0=https://forge.test/")
	w.start()
	app := w.App()
	projects := projectsFolder(t, app)

	start := func(branch string) (protocol.SessionLaunch, protocol.SpawnResultMessage) {
		t.Helper()
		msg := routedStart(app, routedRepository, "")
		msg.Worktree = &protocol.LaunchWorktree{Branch: "origin/" + branch, Existing: protocol.Ptr(true)}
		app.Send(msg)
		placed := testworld.AwaitSession(app, string(msg.ID), func(s protocol.Session) bool { return s.Launch != nil })
		return *placed.Launch, awaitSpawnResult(app, string(msg.ID))
	}

	launch, result := start("feature")
	if kinds := launchKinds(&launch); !slices.Equal(kinds, []string{"repository", "worktree", "terminal"}) {
		t.Errorf("the launch's steps = %v; want the repository step, which clones, before the worktree step", kinds)
	}
	if !result.Success {
		t.Fatalf("starting %s on origin/feature with no clone = %+v; want it cloned and checked out", routedRepository, result)
	}
	if got := strings.TrimSpace(runGit(t, filepath.Join(projects, "shop--feature"), "rev-parse", "HEAD")); got != feature {
		t.Errorf("the worktree of the new clone is at %s; want origin/feature's %s", got, feature)
	}

	late := commitFile(t, pusher, "late.txt", "late\n")
	runGit(t, pusher, "push", "-q", "origin", "HEAD:late")
	if _, result := start("late"); !result.Success {
		t.Fatalf("starting on origin/late, pushed after the clone = %+v; want the branch fetched and checked out", result)
	}
	if got := strings.TrimSpace(runGit(t, filepath.Join(projects, "shop--late"), "rev-parse", "HEAD")); got != late {
		t.Errorf("the worktree of the late branch is at %s; want %s", got, late)
	}
}

func TestAnAgentStartedByRepositoryIsNamedAfterItBeforeItsFolderIsKnown(t *testing.T) {
	inWorldHeldAt(t, []string{pausepoint.LaunchSessionStored}, func(t *testing.T, w *world, held map[string]*testworld.Pause) {
		app := w.App()
		projectsFolder(t, app)
		start := routedStart(app, routedRepository, "")
		start.Agent = string(fakeagent.Claude)
		app.Send(start)
		stored := held[pausepoint.LaunchSessionStored]
		stored.Await()
		for _, s := range w.App().Initial.Sessions {
			if s.ID == start.ID && (s.Directory != "" || s.Label != "shop") {
				t.Errorf("the start of %s with no folder yet shows as %q in %q, want it named shop", routedRepository, s.Label, s.Directory)
			}
		}
		stored.Release()
		failed := testworld.AwaitSession(app, string(start.ID), func(s protocol.Session) bool {
			return strings.Contains(launchShape(s.Launch), "failed")
		})
		if failed.Label != "shop" {
			t.Errorf("the failed start of %s shows as %q, want shop", routedRepository, failed.Label)
		}
		setSetting(t, app, "modules_enabled", "true")
		var listed protocol.TileListResult
		if err := w.Client().RunCommand("tile ls", "", command.TileLsArgs{}, &listed); err != nil {
			t.Fatal(err)
		}
		if !slices.ContainsFunc(listed.Tiles, func(tile protocol.TileListing) bool { return tile.Title == "shop" }) {
			t.Errorf("attn tile ls lists the failed start of %s as %+v, want it titled shop", routedRepository, listed.Tiles)
		}
		setSetting(t, app, "phone_access_enabled", "true")
		phone := connectPhone(t, w, "phone-a", app.SelectedProfile())
		phone.hello(99)
		if onPhone := phone.sessions(); len(onPhone) != 1 || onPhone[0].Title != "shop" {
			t.Errorf("a phone lists the failed start of %s as %+v, want it named shop", routedRepository, onPhone)
		}
	})
}

func TestAnAgentStartedByRepositoryIsTitledFromItsFirstPrompt(t *testing.T) {
	w := newTitlingWorld(t, fakeagent.Claude)
	app := w.App()
	projects := projectsFolder(t, app)
	clone := cloneAt(t, filepath.Join(projects, "shop"), "https://forge.test/acme/shop.git")
	session := w.Spawn(app, fakeagent.Claude, clone, func(m *protocol.SpawnSessionMessage) {
		m.Cwd = ""
		m.Repository = protocol.Ptr(routedRepository)
	})
	agent := w.Launched(session)
	awaitLabel(app, session, "shop")

	app.TypeLine(session, "the login form rejects valid passwords")
	agent.Prompted()
	w.HeadlessTask().Answer("Fix login flow")
	awaitLabel(app, session, "Fix login flow")
}
