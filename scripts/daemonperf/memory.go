package main

import (
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

const (
	betweenActions = 5 * time.Second
	betweenSamples = 30 * time.Second
	betweenReports = 5 * time.Minute
)

func measureMemory(opts options, home string, log *resultLog) error {
	return eachEngine(opts, opts.concurrent, func(e engine) error {
		r, err := startRunning(opts, home, e, "memory")
		if err != nil {
			return err
		}
		defer func() { reportCleanup(r.end()) }()
		if home == largeHome {
			if err := r.openTerminals(opts.terminals); err != nil {
				return err
			}
		}
		s := newSeries(log, "memory", home, e.name)
		watching := newWatch(r.world)
		if err := settle(watching.daemon); err != nil {
			return err
		}
		record := func(label string) error {
			now, err := watching.read()
			if err != nil {
				return err
			}
			s.add(label+": resident", "MiB", float64(now.daemon.Resident)/mebibyte)
			s.add(label+": private", "MiB", float64(now.daemon.Private)/mebibyte)
			s.add(label+": anonymous", "MiB", float64(now.daemon.Anonymous)/mebibyte)
			s.add(label+": peak", "MiB", float64(now.daemon.Peak)/mebibyte)
			s.add(label+": threads", "count", float64(now.daemon.Threads))
			s.add(label+": terminals host resident", "MiB", float64(now.hosts.Resident)/mebibyte)
			return nil
		}
		if err := record("after start"); err != nil {
			return err
		}
		samples, err := lightUse(r, opts.light, watching, fmt.Sprintf("%s on the %s home", e.name, home))
		if err != nil {
			return err
		}
		if err := record("after light use"); err != nil {
			return err
		}
		half := len(samples.hours) / 2
		s.add("growth over the second half of light use: resident", "MiB/h", slope(samples.hours[half:], samples.resident[half:]))
		s.add("growth over the second half of light use: anonymous", "MiB/h", slope(samples.hours[half:], samples.anonymous[half:]))
		return s.save()
	})
}

type memorySamples struct{ hours, resident, anonymous []float64 }

func lightUse(r *running, length time.Duration, watching *watch, name string) (memorySamples, error) {
	var samples memorySamples
	var planted protocol.SeedPlantResult
	if err := r.command(r.app.profile, "seed plant", map[string]any{"title": "Made-up seed in use"}, &planted); err != nil {
		return samples, err
	}
	_, terminal, err := r.app.open(protocol.AgentShellValue, r.work)
	if err != nil {
		return samples, err
	}
	actions := []func(int) error{
		func(i int) error {
			from := r.app.screenLength(terminal)
			if err := r.app.typed(terminal, fmt.Sprintf("printf 'used-%%s\\n' %d\r", i)); err != nil {
				return err
			}
			return r.app.awaitOutput(terminal, from, fmt.Sprintf("used-%d\r", i))
		},
		func(i int) error {
			return r.command(r.app.profile, "seed note", map[string]any{"seed": planted.ID, "text": prose(i, 60)}, nil)
		},
		func(int) error { return r.command(r.app.profile, "seed ls", map[string]any{}, nil) },
		func(int) error {
			r.app.close()
			next, err := r.connect()
			if err != nil {
				return err
			}
			r.app = next
			return r.app.attach(terminal)
		},
		func(int) error {
			session, err := r.app.spawn(protocol.AgentShellValue, r.work)
			if err != nil {
				return err
			}
			return r.app.closeSession(session)
		},
		func(int) error {
			session, err := r.app.spawn("claude", r.work)
			if err != nil {
				return err
			}
			if err := r.awaitLaunch(); err != nil {
				return err
			}
			return r.app.closeSession(session)
		},
		func(int) error {
			return r.command(r.app.profile, "seed show", map[string]any{"seed": planted.ID}, nil)
		},
		func(i int) error {
			return r.command(r.app.profile, "seed plant", map[string]any{"title": fmt.Sprintf("Made-up seed planted in use %d", i), "body": prose(i, 220)}, nil)
		},
	}
	began, sampledAt, reportedAt := time.Now(), time.Time{}, time.Time{}
	for i := 0; time.Since(began) < length; i++ {
		if time.Since(sampledAt) >= betweenSamples {
			now, err := watching.read()
			if err != nil {
				return samples, err
			}
			sampledAt = time.Now()
			resident, anonymous := float64(now.daemon.Resident)/mebibyte, float64(now.daemon.Anonymous)/mebibyte
			samples.hours = append(samples.hours, time.Since(began).Hours())
			samples.resident, samples.anonymous = append(samples.resident, resident), append(samples.anonymous, anonymous)
			if time.Since(reportedAt) >= betweenReports {
				reportedAt = sampledAt
				fmt.Printf("%s %s: resident %.1f MiB, anonymous %.1f MiB, %d actions\n", sampledAt.Format(time.TimeOnly), name, resident, anonymous, i)
			}
		}
		if err := actions[i%len(actions)](i); err != nil {
			return samples, fmt.Errorf("light use action %d: %w", i, err)
		}
		r.app.forget()
		time.Sleep(betweenActions)
	}
	return samples, nil
}

func slope(x, y []float64) float64 {
	var meanX, meanY float64
	for i := range x {
		meanX, meanY = meanX+x[i]/float64(len(x)), meanY+y[i]/float64(len(y))
	}
	var above, below float64
	for i := range x {
		above, below = above+(x[i]-meanX)*(y[i]-meanY), below+(x[i]-meanX)*(x[i]-meanX)
	}
	if below == 0 {
		return 0
	}
	return above / below
}
