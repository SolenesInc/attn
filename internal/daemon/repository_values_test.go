package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/rustvalues"
)

func TestTheRepositoriesOfTheRustDaemon(t *testing.T) {
	const repo = "github.com/o/r"
	clone := func(path, origin string, others ...string) protocol.RepositoryCheckout {
		return protocol.RepositoryCheckout{Path: path, Origin: origin, OtherRemotes: others, Branch: "main"}
	}
	worktree := func(path, of, origin string) protocol.RepositoryCheckout {
		return protocol.RepositoryCheckout{Path: path, MainRepo: protocol.Ptr(of), Origin: origin, Branch: "work"}
	}
	scan := func(checkouts ...protocol.RepositoryCheckout) protocol.RepositoryScan {
		return protocol.RepositoryScan{ProjectsDirectory: "/home/u/projects", Checkouts: append([]protocol.RepositoryCheckout{}, checkouts...)}
	}
	const ssh, https = "git@github.com:o/r.git", "https://github.com/o/r"
	twoClones := scan(clone("/p/longer", ssh), clone("/p/r", https), worktree("/p/longer--x", "/p/longer", ssh))
	fork := scan(clone("/p/fork", "git@github.com:me/r.git", ssh), clone("/p/fork2", "ssh://git@github.com/me/r", https))
	var values struct {
		Placements []daemon.RepositoryPlacementCase `json:"placements"`
		Picks      []daemon.MachinePickCase         `json:"picks"`
	}
	values.Placements = []daemon.RepositoryPlacementCase{
		{Identity: repo, Scan: scan()},
		{Identity: repo, Scan: scan(clone("/p/r", ssh))},
		{Identity: repo, Scan: scan(worktree("/p/r--x", "/p/r", ssh))},
		{Identity: repo, Scan: twoClones},
		{Identity: repo, Scan: twoClones, Uses: map[string]int{"/p/longer--x": 2, "/p/r": 1}},
		{Identity: repo, Scan: twoClones, DefaultClone: "/p/longer"},
		{Identity: repo, Scan: twoClones, DefaultClone: "/p/gone"},
		{Identity: repo, Scan: fork},
		{Identity: repo, Scan: fork, Uses: map[string]int{"/p/fork2": 1}},
		{Identity: "github.com/o/new", Scan: scan(clone("/a/b/one", ssh), clone("/a/two", https), clone("/a/b/three", "git@github.com:o/three.git"))},
		{Identity: "github.com/o/new", Scan: scan(clone("/a/b/one", ssh), clone("/a/two", https))},
		{Identity: "github.com/me/new", Scan: scan(clone("/a/b", "work@github.com:o/r.git"), clone("/a/c", "ssh://git@github.com/o/r/"))},
		{Identity: "git.corp.com/o/r", Scan: twoClones},
	}
	for i := range values.Placements {
		values.Placements[i] = daemon.RepositoryPlacementOf(values.Placements[i])
	}
	reading := func(id string, live, cores, memory int, health protocol.MachineHealth) protocol.MachineReading {
		return protocol.MachineReading{
			ID: id, Name: "box-" + id, Reach: protocol.MachineReachReachable, Health: health, Reason: protocol.Ptr("why " + id), Groups: []string{},
			Agents: protocol.MachineAgents{Live: live},
			Vitals: &protocol.MachineVitals{Capacity: protocol.MachineCapacity{Cores: cores}, MemoryAvailable: memory, Disks: []protocol.MachineDisk{}},
		}
	}
	silent := reading("c", 0, 8, 1, protocol.MachineHealthUnreachable)
	silent.Vitals = nil
	a, b := reading("a", 1, 8, 10, protocol.MachineHealthOk), reading("b", 2, 16, 20, protocol.MachineHealthBusy)
	strained := reading("d", 0, 8, 1, protocol.MachineHealthStrained)
	empty, holds := scan(), scan(clone("/p/r", ssh))
	readings := func(all ...protocol.MachineReading) []protocol.MachineReading { return all }
	scans := func(a, b protocol.RepositoryScan) map[string]protocol.RepositoryScan {
		return map[string]protocol.RepositoryScan{"a": a, "b": b}
	}
	values.Picks = []daemon.MachinePickCase{
		{Readings: readings(a, b), Scans: scans(empty, empty)},
		{Readings: readings(a, b), Scans: scans(empty, empty), TieTo: "a"},
		{Readings: readings(a, b), Scans: scans(empty, holds), TieTo: "a"},
		{Readings: readings(reading("a", 0, 0, 1, protocol.MachineHealthOk), b), Scans: scans(empty, holds)},
		{Readings: readings(a, b, silent, strained), Scans: scans(empty, empty)},
		{Readings: readings(a, b), Scans: map[string]protocol.RepositoryScan{"a": empty}},
		{Readings: readings(a, b), Scans: scans(empty, empty), Offers: map[string]string{"a": ""}},
		{Readings: readings(a, b), Scans: scans(empty, empty), Offers: map[string]string{"a": "no claude", "b": ""}},
		{Readings: readings(a, b, silent), Scans: map[string]protocol.RepositoryScan{"a": empty}, Offers: map[string]string{"a": "no claude"}},
	}
	for i := range values.Picks {
		values.Picks[i] = daemon.MachinePickOf(values.Picks[i], repo)
	}
	rustvalues.Matches(t, "../../rust/attnd/testdata/repositories.json", values)
}
