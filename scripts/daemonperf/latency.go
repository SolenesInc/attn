package main

import (
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

const (
	keys        = 200
	screens     = 20
	gardenAsks  = 50
	pushes      = 30
	launches    = 10
	betweenKeys = 25 * time.Millisecond
)

func measureLatency(opts options, home string, log *resultLog) error {
	all := map[string]*series{}
	for _, e := range opts.engines {
		all[e.name] = newSeries(log, "latency", home, e.name)
	}
	for range opts.runs {
		for _, e := range opts.engines {
			if err := latencyRound(opts, home, e, all[e.name]); err != nil {
				return fmt.Errorf("%s: %w", e.name, err)
			}
		}
	}
	for _, e := range opts.engines {
		if err := all[e.name].save(); err != nil {
			return err
		}
	}
	return nil
}

func latencyRound(opts options, home string, e engine, s *series) (err error) {
	r, err := startRunning(opts, home, e, "latency")
	if err != nil {
		return err
	}
	defer func() { reportCleanup(r.end()) }()
	if home == largeHome {
		if err := r.openTerminals(opts.terminals); err != nil {
			return err
		}
	}
	_, terminal, err := r.app.open(protocol.AgentShellValue, r.work)
	if err != nil {
		return err
	}
	if err := r.app.typed(terminal, "seq 1 3000\r"); err != nil {
		return err
	}
	if err := r.app.awaitOutput(terminal, 0, "\n3000"); err != nil {
		return err
	}
	for _, measure := range []func(*running, string, *series) error{keyEcho, firstScreen, gardenReads, gardenPushes, standInLaunches} {
		if err := measure(r, terminal, s); err != nil {
			return err
		}
		r.app.forget()
	}
	return nil
}

func keyEcho(r *running, terminal string, s *series) error {
	var took []float64
	for i := range keys {
		time.Sleep(betweenKeys)
		if i%50 == 49 {
			if err := r.app.typed(terminal, "\x15"); err != nil {
				return err
			}
			time.Sleep(betweenKeys)
		}
		from := r.app.screenLength(terminal)
		began := time.Now()
		if err := r.app.typed(terminal, "q"); err != nil {
			return err
		}
		if err := r.app.awaitOutput(terminal, from, "q"); err != nil {
			return err
		}
		took = append(took, milliseconds(time.Since(began)))
	}
	s.add("key typed and echoed, median", "ms", median(took))
	s.add("key typed and echoed, p99", "ms", percentile(took, 0.99))
	return r.app.typed(terminal, "\x15")
}

func firstScreen(r *running, terminal string, s *series) error {
	var state, screen []float64
	var size int
	meter := newMeter(r.pid())
	before, err := meter.read()
	if err != nil {
		return err
	}
	for range screens {
		began := time.Now()
		second, err := r.connect()
		if err != nil {
			return err
		}
		state = append(state, milliseconds(time.Since(began)))
		size = second.initial
		began = time.Now()
		err = second.attach(terminal)
		screen = append(screen, milliseconds(time.Since(began)))
		second.close()
		if err != nil {
			return err
		}
	}
	after, err := meter.read()
	if err != nil {
		return err
	}
	s.add("client connects to first state", "ms", median(state))
	s.add("first state size", "KiB", float64(size)/1024)
	s.add("attach to terminal screen", "ms", median(screen))
	s.add("daemon CPU per connect and attach", "ms", milliseconds(after.CPU-before.CPU)/screens)
	return nil
}

func gardenReads(r *running, _ string, s *series) error {
	var planted protocol.SeedPlantResult
	if err := r.command(r.app.profile, "seed plant", map[string]any{"title": "Made-up seed to read", "body": prose(1, 220)}, &planted); err != nil {
		return err
	}
	reads := []struct {
		name string
		args map[string]any
	}{
		{"seed ls", map[string]any{}},
		{"seed ready", map[string]any{"all": true}},
		{"seed show", map[string]any{"seed": planted.ID}},
		{"seed search", map[string]any{"query": "waits"}},
	}
	for _, read := range reads {
		message := commandMessage(r.app.profile, read.name, read.args)
		if _, _, _, err := r.ask(message); err != nil {
			return err
		}
		time.Sleep(time.Second)
		meter := newMeter(r.pid())
		before, err := meter.read()
		if err != nil {
			return err
		}
		var took []float64
		for range gardenAsks {
			_, _, total, err := r.ask(message)
			if err != nil {
				return err
			}
			took = append(took, milliseconds(total))
		}
		after, err := meter.read()
		if err != nil {
			return err
		}
		s.add(read.name+", time", "ms", median(took))
		s.add(read.name+", daemon CPU each", "ms", milliseconds(after.CPU-before.CPU)/gardenAsks)
	}
	return nil
}

func gardenPushes(r *running, _ string, s *series) error {
	var planted protocol.SeedPlantResult
	if err := r.command(r.app.profile, "seed plant", map[string]any{"title": "Made-up seed to change"}, &planted); err != nil {
		return err
	}
	time.Sleep(time.Second)
	r.app.forget()
	meter := newMeter(r.pid())
	before, err := meter.read()
	if err != nil {
		return err
	}
	var took []float64
	for i := range pushes {
		r.app.forget()
		began := time.Now()
		if err := r.app.send(protocol.SeedNoteMessage{Cmd: protocol.CmdSeedNote, RequestID: protocol.Ptr(r.app.requestID()), SeedID: planted.ID, Body: fmt.Sprintf("made-up note %d", i)}); err != nil {
			return err
		}
		if err := r.app.awaitAny(protocol.EventGardenSeedsUpdated, protocol.EventGardenSeedsChanged); err != nil {
			return err
		}
		took = append(took, milliseconds(time.Since(began)))
		time.Sleep(100 * time.Millisecond)
	}
	after, err := meter.read()
	if err != nil {
		return err
	}
	s.add("seed note to garden push", "ms", median(took))
	s.add("daemon CPU per seed note and push", "ms", milliseconds(after.CPU-before.CPU)/pushes)
	return nil
}

func standInLaunches(r *running, _ string, s *series) error {
	var took []float64
	for range launches {
		began := time.Now()
		session, err := r.app.spawn("claude", r.work)
		if err != nil {
			return err
		}
		if err := r.awaitLaunch(); err != nil {
			return err
		}
		took = append(took, milliseconds(time.Since(began)))
		if err := r.app.closeSession(session); err != nil {
			return err
		}
	}
	s.add("stand-in agent launch", "ms", median(took))
	return nil
}
