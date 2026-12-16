package daemon

import (
	"cmp"
	"context"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/machinehealth"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
)

// A machine that does not answer machine_vitals within the bridge's stall time is unreachable (D8 of s-q3a6rm).
const machineAnswerWithin = bridge.StallAfter

const machineAnswerTimer stepclock.Name = "machines-read"

var unansweredReason = map[protocol.MachineReach]string{
	protocol.MachineReachConnecting:  "the bridge is connecting",
	protocol.MachineReachUnreachable: "the bridge is down",
}

func (d *Daemon) machineCommands() map[string]command.Handler {
	return map[string]command.Handler{"machine ls": command.Typed(d.runMachineLs), "machine ps": command.Typed(d.runMachinePs)}
}

func (d *Daemon) runMachineLs(ctx context.Context, _ command.Caller, _ command.MachineLsArgs) (any, error) {
	machines, err := d.readMachines(ctx)
	if err != nil {
		return nil, err
	}
	return protocol.MachinesResult{Machines: machines}, nil
}

func (d *Daemon) handleMachinesRead(client *wsClient, msg *protocol.MachinesReadMessage) {
	result := protocol.MachinesReadResultMessage{Event: protocol.EventMachinesReadResult, RequestID: msg.RequestID, Machines: []protocol.MachineReading{}}
	machines, err := d.readMachines(d.life.Context())
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success, result.Machines = true, machines
	}
	d.sendToClient(client, result)
}

// readMachines asks every machine of the home for its vitals at once and returns one reading for each, the home
// first and then the outposts by name.
func (d *Daemon) readMachines(ctx context.Context) ([]protocol.MachineReading, error) {
	if !d.on(setting.MachinesEnabled) {
		return nil, setting.MachinesEnabled.Refusal()
	}
	readings, err := d.machineReadings()
	if err != nil {
		return nil, err
	}
	ctx, stop := d.answeringWithin(ctx, machineAnswerTimer, machineAnswerWithin)
	defer stop()
	d.answerVitals(ctx, readings, false)
	return readings, nil
}

// answeringWithin is ctx ended once limit has passed, with the cause that a machine did not answer within limit.
func (d *Daemon) answeringWithin(ctx context.Context, timer stepclock.Name, limit time.Duration) (context.Context, func()) {
	ctx, cancel := context.WithCancelCause(ctx)
	deadline := d.clock.AfterFunc(timer, limit, func() { cancel(fmt.Errorf("did not answer within %s", limit)) })
	return ctx, func() {
		deadline.Stop()
		cancel(nil)
	}
}

// answerVitals asks each machine of readings that can answer for its vitals, all at once, and gives each reading its
// health. A machine that has not answered when ctx ends is unreachable for this reading, for the reason ctx ended.
func (d *Daemon) answerVitals(ctx context.Context, readings []protocol.MachineReading, atOnce bool) {
	type answer struct {
		index  int
		vitals protocol.MachineVitals
		err    error
	}
	answers := make(chan answer, len(readings))
	pending := 0
	for i, reading := range readings {
		if reading.Reach != protocol.MachineReachHere && reading.Reach != protocol.MachineReachReachable {
			continue
		}
		host := reading.ID
		if d.life.Go("machineVitals", func() {
			vitals, err := Call[protocol.MachineVitals](ctx, d.router(), protocol.MachineVitalsMessage{Cmd: protocol.CmdMachineVitals, Host: host, AtOnce: protocol.Ptr(atOnce)})
			if ctx.Err() == nil {
				answers <- answer{index: i, vitals: vitals, err: err}
			}
		}) {
			pending++
		} else {
			readings[i].Reason = protocol.Ptr(errDaemonStopping.Error())
		}
	}
collect:
	for range pending {
		var reply answer
		select {
		case reply = <-answers:
		case <-ctx.Done():
			select {
			case reply = <-answers:
			default:
				break collect
			}
		}
		reading := &readings[reply.index]
		if reply.err != nil {
			reading.Reason = protocol.Ptr(reply.err.Error())
		} else {
			reading.Vitals = &reply.vitals
		}
	}
	for i := range readings {
		reading := &readings[i]
		if reading.Vitals == nil {
			reading.Health = protocol.MachineHealthUnreachable
			if reading.Reason == nil {
				reason := unansweredReason[reading.Reach]
				if cause := context.Cause(ctx); reason == "" && cause != nil {
					reason = cause.Error()
				}
				reading.Reason = protocol.Ptr(reason)
			}
			continue
		}
		health, reason := machinehealth.Of(*reading.Vitals)
		reading.Health, reading.Reason = health, nil
		if reason != "" {
			reading.Reason = protocol.Ptr(reason)
		}
	}
}

// callMachine runs msg on the machine it names, and gives up when that machine has not answered within
// machineAnswerWithin, as a stalled bridge would otherwise hold the caller until the bridge is lost.
func callMachine[R any](d *Daemon, ctx context.Context, msg protocol.Placed) (R, error) {
	ctx, stop := d.answeringWithin(ctx, machineAnswerTimer, machineAnswerWithin)
	defer stop()
	answer, err := Call[R](ctx, d.router(), msg)
	if err != nil && ctx.Err() != nil {
		err = context.Cause(ctx)
	}
	return answer, err
}

// machineReadings is what the home knows of each machine before it asks: its name, reach and agents.
func (d *Daemon) machineReadings() ([]protocol.MachineReading, error) {
	self, err := d.store.SelfMachine()
	if err != nil {
		return nil, err
	}
	rows, err := d.store.ListOutposts()
	if err != nil {
		return nil, err
	}
	slices.SortFunc(rows, func(a, b store.Machine) int { return cmp.Compare(strings.ToLower(a.Name), strings.ToLower(b.Name)) })
	agents := map[string]*protocol.MachineAgents{}
	for _, session := range d.store.List("") {
		if session.State == protocol.SessionStateRecoverable {
			continue
		}
		id := d.machineOnWire(session.Host).ID()
		count := agents[id]
		if count == nil {
			count = &protocol.MachineAgents{}
			agents[id] = count
		}
		count.Live++
		if session.State == protocol.SessionStateWorking {
			count.Working++
		}
	}
	agentsOn := func(id string) protocol.MachineAgents {
		if count := agents[id]; count != nil {
			return *count
		}
		return protocol.MachineAgents{}
	}
	readings := []protocol.MachineReading{{ID: self.ID, Name: self.Name, Reach: protocol.MachineReachHere, Agents: agentsOn(self.ID), Groups: self.Groups, Clones: d.lastScan(self.ID)}}
	home := d.enrollmentStatus().IsHome()
	r := &d.outposts
	r.mu.Lock()
	defer r.mu.Unlock()
	for _, row := range rows {
		_, reach := outpostReach(home, r.dialers[row.ID])
		readings = append(readings, protocol.MachineReading{ID: row.ID, Name: row.Name, Reach: protocol.MachineReach(reach), Agents: agentsOn(row.ID), Groups: row.Groups, Clones: d.lastScan(row.ID)})
	}
	return readings, nil
}
