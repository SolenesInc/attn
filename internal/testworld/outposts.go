package testworld

import (
	"os"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

type OutpostPair struct {
	Home, Outpost     *Stack
	SSH               *SSH
	App               *Peer
	Host, Destination string
}

func (p *OutpostPair) Disconnect() {
	p.SSH.Fail(p.Destination, "ssh: connect to host machine port 22: No route to host")
	p.SSH.ExitMaster(p.Home, p.Host)
}

func (p *OutpostPair) Reconnect() {
	p.SSH.Restore(p.Destination)
}

// PrepareOutpostPair runs the outpost on the attn that ATTN_E2E_OUTPOST_BIN names, so that the daemon of one attnd is
// tested as the home of another's. An outpost that a test gave a build of its own keeps it.
func PrepareOutpostPair(t *testing.T, home, outpost *Stack) *OutpostPair {
	t.Helper()
	if other := os.Getenv("ATTN_E2E_OUTPOST_BIN"); other != "" && outpost.binary == AttnBinary(t) {
		outpost.binary = other
	}
	ssh := NewSSH(t)
	ssh.Use(home.World)
	return &OutpostPair{Home: home, Outpost: outpost, SSH: ssh, Destination: "outpost"}
}
func (p *OutpostPair) Start() {
	p.Home.T.Helper()
	p.Outpost.Start()
	p.Home.Start()
	p.Connect()
}
func (p *OutpostPair) Connect() {
	p.Home.T.Helper()
	p.App = p.Home.App()
	p.Host = p.Enroll("outpost", p.Destination, p.Outpost)
}

func (p *OutpostPair) Enroll(name, destination string, outpost *Stack) string {
	p.Home.T.Helper()
	p.SSH.Route(destination, outpost)
	p.App.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: name, Destination: destination})
	var host string
	Await(p.App, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		for _, row := range m.Outposts {
			if row.Name == name && row.State == protocol.OutpostStateConnected {
				host = row.ID
				return true
			}
		}
		return false
	})
	return host
}
