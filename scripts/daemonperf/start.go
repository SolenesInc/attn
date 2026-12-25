package main

import (
	"fmt"
	"os"
	"path/filepath"
	"time"
)

func measureStart(opts options, home string, log *resultLog) error {
	all := map[string]*series{}
	for _, e := range opts.engines {
		all[e.name] = newSeries(log, "start", home, e.name)
	}
	for range opts.runs {
		for _, e := range opts.engines {
			if err := startRound(opts, home, e, all[e.name]); err != nil {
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

func startRound(opts options, home string, e engine, s *series) error {
	if home == emptyHome {
		root := filepath.Join(opts.work, "first-"+e.name)
		if err := os.RemoveAll(root); err != nil {
			return err
		}
		w, err := newWorld(opts, e, root)
		if err != nil {
			return err
		}
		if err := timedStart(w, "first ever start: ", s); err != nil {
			reportCleanup(w.close())
			return err
		}
		if err := w.close(); err != nil {
			return err
		}
	}
	w, err := freshWorld(opts, home, e, "start")
	if err != nil {
		return err
	}
	defer func() { reportCleanup(w.close()) }()
	if err := timedStart(w, "", s); err != nil {
		return err
	}
	if home == emptyHome {
		return nil
	}
	r := &running{world: w}
	if _, err := w.start(); err != nil {
		return err
	}
	if r.app, err = w.connect(); err != nil {
		return err
	}
	err = r.openTerminals(opts.terminals)
	r.app.close()
	if err != nil {
		return err
	}
	w.stop()
	return timedStart(w, fmt.Sprintf("%d open terminals: ", opts.terminals), s)
}

func timedStart(w *world, label string, s *series) error {
	started, err := w.start()
	if err != nil {
		return err
	}
	a, err := w.connect()
	if err != nil {
		return err
	}
	answered := time.Since(started.began)
	now, err := newMeter(w.pid()).read()
	a.close()
	if err != nil {
		return err
	}
	w.stop()
	s.add(label+"exec to ready", "ms", milliseconds(started.ready))
	s.add(label+"exec to first screen", "ms", milliseconds(answered))
	s.add(label+"CPU until first screen", "ms", milliseconds(now.CPU+now.ChildCPU))
	return nil
}

func milliseconds(d time.Duration) float64 { return float64(d) / float64(time.Millisecond) }
