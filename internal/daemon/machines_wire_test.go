package daemon_test

import (
	"context"
	"encoding/json"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
	"golang.org/x/crypto/ssh"
)

func TestMachineReadingsFinishAndRecoverWhenTheHomeDiskProbeStalls(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		held := w.PauseAt(pausepoint.MachineVitalsDisksReading)
		var outpostStalled atomic.Bool
		startFarOutpostWith(t, w, nil, bridge.Handlers{
			daemon.BridgeCall: func(_ *bridge.Conn, incoming ssh.NewChannel) {
				bridge.Answer(incoming, func(ctx context.Context, raw []byte) (any, error) {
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
		setSetting(t, app, "machines_enabled", "true")
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: outpostAddress.String()})
		testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		})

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

		start := time.Now()
		go readWeb("stalled")
		held.Await()
		commandStart := time.Now()
		go readCommand()
		synctest.Wait()
		w.advance(bridge.StallAfter - time.Since(start))

		var reply protocol.MachinesReadResultMessage
		select {
		case reply = <-web:
		default:
			t.Fatal("machines_read had no result at the deadline with the home probe still blocked")
		}
		if !reply.Success {
			t.Fatalf("machines_read failed: %s", protocol.Deref(reply.Error))
		}
		requireMachineTimeoutAndOutpostVitals(t, reply.Machines)

		w.advance(bridge.StallAfter - time.Since(commandStart))
		var listed commandAnswer
		select {
		case listed = <-command:
		default:
			t.Fatal("machine ls had no result at the deadline with the home probe still blocked")
		}
		if listed.err != nil {
			t.Fatal(listed.err)
		}
		requireMachineTimeoutAndOutpostVitals(t, listed.result.Machines)
		t.Log("WebSocket and machine ls returned the completed outpost row at their deadlines")

		go readWeb("still-stalled")
		synctest.Wait()
		w.advance(bridge.StallAfter)
		select {
		case reply = <-web:
			requireMachineTimeoutAndOutpostVitals(t, reply.Machines)
		default:
			t.Fatal("the next read waited past its deadline on the same blocked disk")
		}

		held.Release()
		readWeb("recovered")
		reply = <-web
		if !reply.Success || len(reply.Machines) != 2 || reply.Machines[0].Vitals == nil || reply.Machines[1].Vitals == nil {
			t.Fatalf("read after releasing the probe = %+v, want both machines' vitals", reply)
		}
		t.Log("a fresh request returned the home vitals once its disk answered")

		outpostStalled.Store(true)
		go readWeb("outpost-stalled")
		synctest.Wait()
		w.advance(bridge.StallAfter)
		select {
		case reply = <-web:
		default:
			t.Fatal("machines_read had no result at the deadline with the outpost still answering nothing")
		}
		if !reply.Success || len(reply.Machines) != 2 || reply.Machines[0].Vitals == nil {
			t.Fatalf("read with a stalled outpost = %+v, want the completed home reading", reply)
		}
		requireMachineTimeout(t, reply.Machines[1], protocol.MachineReachReachable)
	})
}

func TestMachineDiskProbeDoesNotHoldDaemonShutdown(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		held := w.PauseAt(pausepoint.MachineVitalsDisksReading)
		app := w.App()
		setSetting(t, app, "machines_enabled", "true")
		app.Send(protocol.MachinesReadMessage{Cmd: protocol.CmdMachinesRead, RequestID: "stopping"})
		release := held.Take()
		defer release()

		finish := w.beginStop(t)
		stopped := make(chan struct{})
		go func() {
			finish()
			close(stopped)
		}()
		synctest.Wait()
		select {
		case <-stopped:
			t.Log("daemon shutdown returned while the disk probe remained blocked")
		default:
			release()
			<-stopped
			t.Fatal("daemon shutdown waited for the blocked disk probe")
		}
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
