package main

import (
	"fmt"
	"time"
)

const (
	// gardenreadperf calls a daemon idle below this many CPU milliseconds a second.
	settleRate     = 20.0
	settleWindow   = 5 * time.Second
	settleAtMost   = 3 * time.Minute
	settleAfter    = 30 * time.Second
	watchedScreens = 4
	idleSlices     = 10
)

func settle(m *meter) error {
	for began := time.Now(); time.Since(began) < settleAtMost; {
		before, err := m.read()
		if err != nil {
			return err
		}
		time.Sleep(settleWindow)
		after, err := m.read()
		if err != nil {
			return err
		}
		if milliseconds(after.CPU-before.CPU)/settleWindow.Seconds() <= settleRate {
			break
		}
	}
	time.Sleep(settleAfter)
	return nil
}

type sampled struct {
	daemon usage
	hosts  usage
}

type watch struct {
	w      *world
	daemon *meter
	hosts  map[int]*meter
}

func newWatch(w *world) *watch {
	return &watch{w: w, daemon: newMeter(w.pid()), hosts: map[int]*meter{}}
}

func (w *watch) read() (sampled, error) {
	daemon, err := w.daemon.read()
	if err != nil {
		return sampled{}, err
	}
	out := sampled{daemon: daemon}
	for _, pid := range w.w.terminalsHosts() {
		if w.hosts[pid] == nil {
			w.hosts[pid] = newMeter(pid)
		}
		host, err := w.hosts[pid].read()
		if err != nil {
			return sampled{}, err
		}
		out.hosts.CPU += host.CPU
		out.hosts.Wakeups += host.Wakeups
		out.hosts.Resident += host.Resident
	}
	return out, nil
}

func (w *watch) window(length time.Duration, s *series, label string) error {
	slice := length / idleSlices
	before, err := w.read()
	if err != nil {
		return err
	}
	for range idleSlices {
		began, now := time.Now(), before
		for time.Since(began) < slice {
			time.Sleep(min(time.Second, slice-time.Since(began)))
			if now, err = w.read(); err != nil {
				return err
			}
		}
		seconds := time.Since(began).Seconds()
		s.add(label+": daemon CPU", "ms/s", milliseconds(now.daemon.CPU-before.daemon.CPU)/seconds)
		s.add(label+": daemon wake-ups", "/s", float64(now.daemon.Wakeups-before.daemon.Wakeups)/seconds)
		s.add(label+": CPU of programs it ran", "ms/s", milliseconds(now.daemon.ChildCPU-before.daemon.ChildCPU)/seconds)
		if now.hosts.Resident > 0 {
			s.add(label+": terminals host CPU", "ms/s", milliseconds(now.hosts.CPU-before.hosts.CPU)/seconds)
			s.add(label+": terminals host wake-ups", "/s", float64(now.hosts.Wakeups-before.hosts.Wakeups)/seconds)
		}
		before = now
	}
	return nil
}

func measureIdle(opts options, home string, log *resultLog) error {
	return eachEngine(opts, opts.concurrent, func(e engine) (err error) {
		w, err := freshWorld(opts, home, e, "idle")
		if err != nil {
			return err
		}
		r := &running{world: w}
		defer func() { reportCleanup(r.end()) }()
		if _, err := w.start(); err != nil {
			return err
		}
		s := newSeries(log, "idle", home, e.name)
		watching := newWatch(w)
		phase := func(label string) error {
			if err := settle(watching.daemon); err != nil {
				return err
			}
			return watching.window(opts.idle, s, label)
		}
		if err := phase("no client"); err != nil {
			return err
		}
		if r.app, err = w.connect(); err != nil {
			return err
		}
		if err := phase("one client"); err != nil {
			return err
		}
		if err := r.openTerminals(opts.terminals); err != nil {
			return err
		}
		for _, terminal := range r.terminals[:min(watchedScreens, len(r.terminals))] {
			if err := r.app.attach(terminal); err != nil {
				return err
			}
		}
		if err := phase(fmt.Sprintf("one client, %d quiet terminals", opts.terminals)); err != nil {
			return err
		}
		return s.save()
	})
}
