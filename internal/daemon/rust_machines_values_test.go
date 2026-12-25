package daemon_test

import (
	"fmt"
	"maps"
	"math/rand/v2"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/rustvalues"
	"github.com/victorarias/attn/internal/setting"
)

type rustMachineValues struct {
	Processes []rustProcesses `json:"processes"`
	Links     [][3]string     `json:"links"`
}

// rustProcesses is one process table, arranged for a request and then shown to a profile that owns one of its sessions.
type rustProcesses struct {
	Table    []rustProcess                    `json:"table"`
	WindowNs int64                            `json:"window_ns"`
	Owners   []*protocol.MachineProcessOwner  `json:"owners"`
	Roots    map[int]int                      `json:"roots"`
	Asked    protocol.MachineProcessesMessage `json:"asked"`
	Arranged protocol.MachineProcesses        `json:"arranged"`
	Hides    protocol.MachineProcessesMessage `json:"hides"`
	Foreign  []bool                           `json:"foreign"`
	Shown    protocol.MachineProcesses        `json:"shown"`
}

type rustProcess struct {
	PID        int     `json:"pid"`
	Parent     int     `json:"parent"`
	StartedNs  int64   `json:"started_ns"`
	Name       string  `json:"name"`
	Command    string  `json:"command"`
	User       string  `json:"user"`
	CPUCores   float64 `json:"cpu_cores"`
	EndedCores float64 `json:"ended_cores"`
	Memory     uint64  `json:"memory"`
	Unreadable bool    `json:"unreadable"`
}

func rustProcessesOf(d *daemon.Daemon, mine string, seed uint64) rustProcesses {
	random := rand.New(rand.NewPCG(seed, 7))
	names := []string{"cargo", "Rustc", "zsh", "ÉDITEUR", "attnd", "node"}
	said := rustProcesses{
		WindowNs: random.Int64N(3e9),
		Roots:    map[int]int{},
		Owners: []*protocol.MachineProcessOwner{
			{Kind: protocol.MachineProcessOwnerKindAttn, Name: "attn"},
			{Kind: protocol.MachineProcessOwnerKindSession, ID: protocol.Ptr("own"), Name: "Fix the Build"},
			{Kind: protocol.MachineProcessOwnerKindSession, ID: protocol.Ptr("foreign"), Name: "secret plan"},
			{Kind: protocol.MachineProcessOwnerKindTerminal, ID: protocol.Ptr("loose"), Name: "zsh"},
			{Kind: protocol.MachineProcessOwnerKindProgram, Name: "Rustc"},
		},
	}
	table := machinevitals.ProcessTable{Window: time.Duration(said.WindowNs)}
	roots := map[int]*protocol.MachineProcessOwner{}
	for i := range 4 + random.IntN(12) {
		pid := 10 + i
		p := rustProcess{
			PID: pid, Parent: 9 + random.IntN(i+3), StartedNs: 1_700_000_000_000_000_000 + random.Int64N(1e10)*int64(random.IntN(3)),
			Name: names[random.IntN(len(names))], User: "u", CPUCores: float64(random.IntN(5)) / 4, Memory: uint64(random.IntN(4)) << 20,
			Unreadable: random.IntN(6) == 0, EndedCores: float64(max(random.IntN(7)-3, 0)) / 4,
		}
		p.Command = "/bin/" + p.Name + " build"
		if random.IntN(30) == 0 {
			p.Command = strings.Repeat("é", 2047+random.IntN(3)) + strings.Repeat("x", random.IntN(3))
		}
		said.Table = append(said.Table, p)
		table.Processes = append(table.Processes, machinevitals.Process{
			PID: p.PID, Parent: p.Parent, Started: time.Unix(0, p.StartedNs), Name: p.Name, Command: p.Command, User: p.User,
			CPUCores: p.CPUCores, EndedCores: p.EndedCores, Memory: p.Memory, Unreadable: p.Unreadable,
		})
		if random.IntN(3) == 0 {
			owner := random.IntN(len(said.Owners))
			said.Roots[pid], roots[pid] = owner, said.Owners[owner]
		}
	}
	ask := func() protocol.MachineProcessesMessage {
		msg := protocol.MachineProcessesMessage{Cmd: protocol.CmdMachineProcesses, Limit: random.IntN(20) - 1, Sort: protocol.MachineProcessSortCpu}
		if random.IntN(2) == 0 {
			msg.Sort = protocol.MachineProcessSortMemory
		}
		if random.IntN(2) == 0 {
			msg.Filter = protocol.Ptr([]string{" RUST", "zsh", "secret", "attn", "éd", "build", "  "}[random.IntN(7)])
		}
		if random.IntN(2) == 0 {
			msg.Each = protocol.Ptr(1 + random.IntN(2))
			if random.IntN(3) > 0 {
				msg.Expand = protocol.Ptr([]string{"attn", "outside", "own", "foreign", "loose"}[random.IntN(5)])
			}
		}
		return msg
	}
	said.Asked, said.Hides = ask(), ask()
	said.Arranged = daemon.ArrangeProcesses(table, roots, said.Asked)
	said.Foreign = []bool{}
	for _, group := range said.Arranged.Groups {
		said.Foreign = append(said.Foreign, d.IsForeignProcessOwner(group.Owner, mine))
	}
	again := daemon.ArrangeProcesses(table, roots, said.Asked)
	said.Shown = d.RedactForeignProcessOwners(again, mine, said.Hides)
	return said
}

func TestTheRustDaemonsMachineValuesAreWhatGoAnswers(t *testing.T) {
	d, profiles := daemon.NewWithSessionsOfProfiles(t, map[protocol.SessionID]string{"own": "Mine", "foreign": "Theirs"})
	var values rustMachineValues
	for seed := range uint64(24) {
		values.Processes = append(values.Processes, rustProcessesOf(d, profiles["own"], seed))
	}
	link := func(cmd, field string, msg any) {
		values.Links = append(values.Links, [3]string{cmd, field, fmt.Sprint(daemon.MachineLinkRefusal(cmd, msg))})
	}
	for _, cmd := range append(slices.Sorted(maps.Keys(daemon.MachineLinkCommands())), protocol.CmdSpawnSession, protocol.CmdMachineSignal) {
		if cmd != protocol.CmdSetSetting && cmd != protocol.CmdAttachSession {
			link(cmd, "", nil)
		}
	}
	for _, policy := range []protocol.AttachPolicy{"", protocol.AttachPolicyRevive} {
		link(protocol.CmdAttachSession, string(policy), &protocol.AttachSessionMessage{AttachPolicy: protocol.Ptr(policy)})
	}
	for _, key := range []string{setting.ProjectsDirectory.Key, setting.MachinesEnabled.Key, "no_such", "", setting.DisabledPlugins.Key, setting.TerminalExecutable.Key, "claude_terminal_executable", "my-agent_chat_executable", " Mine_terminal_executable", "foo bar_terminal_executable", "-x_chat_executable"} {
		link(protocol.CmdSetSetting, key, &protocol.SetSettingMessage{Key: key})
	}
	rustvalues.Matches(t, "../../rust/attnd/testdata/machines.json", values)
}
