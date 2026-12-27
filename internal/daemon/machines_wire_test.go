package daemon_test

import (
	"context"
	"encoding/json"
	"sync/atomic"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestMachineReadingsFinishAndRecoverWhenTheHomeDiskProbeStalls(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		held := w.PauseAt(pausepoint.MachineVitalsDisksReading)
		endEachWindow(w, machinevitals.WindowTimer)
		endEachWindow(w, machinevitals.ProcessWindowTimer)
		var outpostStalled atomic.Bool
		startFarOutpostWith(t, w, nil, bridge.Handlers{
			daemon.BridgeCall: func(_ *bridge.Conn, incoming bridge.NewChannel) {
				go bridge.Answer(incoming, func(ctx context.Context, raw []byte) (any, error) {
					var msg protocol.MachineVitalsMessage
					if err := json.Unmarshal(raw, &msg); err != nil {
						return nil, err
					}
					if msg.Cmd != protocol.CmdMachineVitals {
						return struct{}{}, nil
					}
					if outpostStalled.Load() {
						<-ctx.Done()
						return nil, ctx.Err()
					}
					return protocol.MachineVitals{
						Capacity:     protocol.MachineCapacity{Cores: 4},
						CpuBusyCores: 4,
					}, nil
				})
			},
		})
		app, cli := w.App(), w.Client()
		w.awaitTimer(daemon.MachineLoadTimer)
		setSetting(t, app, "machines_enabled", "true")
		w.clock.Fire(daemon.MachineLoadTimer)
		w.awaitTimer(daemon.MachineLoadTimer)
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		far := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID
		farAnswered := w.PassesOf(machineAnswered("machineVitals", far))
		homeAnswered := w.PassesOf(machineAnswered("machineVitals", "here"))

		web := make(chan protocol.MachinesReadResultMessage, 1)
		readWeb := func(id string) {
			web <- testworld.Request(app, protocol.MachinesReadMessage{Cmd: protocol.CmdMachinesRead, RequestID: id},
				protocol.EventMachinesReadResult, func(m protocol.MachinesReadResultMessage) bool { return m.RequestID == id })
		}
		type commandAnswer struct {
			result protocol.MachinesResult
			err    error
		}
		command := make(chan commandAnswer, 1)
		readCommand := func() {
			var result protocol.MachinesResult
			err := cli.RunCommand("machine ls", "", struct{}{}, &result)
			command <- commandAnswer{result, err}
		}

		go readWeb("stalled")
		held.Await()
		<-farAnswered
		go readCommand()
		<-farAnswered
		w.advance(bridge.StallAfter)

		reply := <-web
		if !reply.Success {
			t.Fatalf("machines_read failed: %s", protocol.Deref(reply.Error))
		}
		requireMachineTimeoutAndOutpostVitals(t, reply.Machines)

		listed := <-command
		if listed.err != nil {
			t.Fatal(listed.err)
		}
		requireMachineTimeoutAndOutpostVitals(t, listed.result.Machines)
		t.Log("WebSocket and machine ls returned the completed outpost row at their deadlines")

		go readWeb("still-stalled")
		<-farAnswered
		w.advance(bridge.StallAfter)
		reply = <-web
		requireMachineTimeoutAndOutpostVitals(t, reply.Machines)

		held.Release()
		readWeb("recovered")
		reply = <-web
		if !reply.Success || len(reply.Machines) != 2 || reply.Machines[0].Vitals == nil || reply.Machines[1].Vitals == nil {
			t.Fatalf("read after releasing the probe = %+v, want both machines' vitals", reply)
		}
		t.Log("a fresh request returned the home vitals once its disk answered")
		<-homeAnswered
		<-farAnswered

		outpostStalled.Store(true)
		go readWeb("outpost-stalled")
		<-homeAnswered
		w.advance(bridge.StallAfter)
		reply = <-web
		if !reply.Success || len(reply.Machines) != 2 || reply.Machines[0].Vitals == nil {
			t.Fatalf("read with a stalled outpost = %+v, want the completed home reading", reply)
		}
		requireMachineTimeout(t, reply.Machines[1], protocol.MachineReachReachable)
	})
}

func requireMachineTimeoutAndOutpostVitals(t *testing.T, machines []protocol.MachineReading) {
	t.Helper()
	if len(machines) != 2 {
		t.Fatalf("machine readings = %+v, want home and outpost", machines)
	}
	home, outpost := machines[0], machines[1]
	requireMachineTimeout(t, home, protocol.MachineReachHere)
	if outpost.Name != "far" || outpost.Reach != protocol.MachineReachReachable || outpost.Health != protocol.MachineHealthBusy || outpost.Vitals == nil || outpost.Vitals.CpuBusyCores != 4 {
		t.Errorf("outpost reading = %+v, want its completed busy reading", outpost)
	}
}

func requireMachineTimeout(t *testing.T, reading protocol.MachineReading, reach protocol.MachineReach) {
	t.Helper()
	if reading.Reach != reach || reading.Health != protocol.MachineHealthUnreachable || reading.Vitals != nil || protocol.Deref(reading.Reason) != "did not answer within 3s" {
		t.Errorf("reading = %+v (%q), want a timeout without vitals and reach %s", reading, protocol.Deref(reading.Reason), reach)
	}
}
