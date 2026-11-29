package daemon

import (
	"errors"
	"fmt"
	"net/http"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/brout/decision"
	"github.com/victorarias/brout/provider"
	"github.com/victorarias/brout/provider/systemone"
	"github.com/victorarias/brout/router"
)

const (
	// The slowest of 1,076 TypeSafe calls in the stop-classifier eval took 1.10 s (F4 on s-8jexwq).
	broutTimeout                     = 5 * time.Second
	BroutAttemptTimer stepclock.Name = "brout_attempt"
	broutRoute                       = "typesafe/jev-latest"
)

type broutRouter struct {
	mu       sync.Mutex
	current  *router.Router
	building bool
	stale    bool
}

func (b *broutRouter) router() *router.Router {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.current
}

func (d *Daemon) buildBroutRouter(keyChanged bool) {
	b := &d.brout
	b.mu.Lock()
	if b.building {
		b.stale = b.stale || keyChanged
		b.mu.Unlock()
		return
	}
	b.building = true
	b.mu.Unlock()
	release := d.clock.Hold()
	built := d.life.Go("broutRouter", func() {
		defer release()
		for {
			r := d.readBroutRouter()
			b.mu.Lock()
			if b.stale {
				b.stale = false
				b.mu.Unlock()
				continue
			}
			b.current, b.building = r, false
			b.mu.Unlock()
			return
		}
	})
	if !built {
		release()
		b.mu.Lock()
		b.building = false
		b.mu.Unlock()
	}
}

func (d *Daemon) readBroutRouter() *router.Router {
	key, err := d.store.Secret(setting.BroutTypeSafeKey.Key)
	if err != nil {
		d.logf("brout: read the TypeSafe key: %v", err)
		return nil
	}
	if key == "" {
		return nil
	}
	return d.newBroutRouter(key)
}

func (d *Daemon) newBroutRouter(key string) *router.Router {
	spec := systemone.TypeSafe
	if url := config.TypeSafeURL(); url != "" {
		spec.BaseURL = url
	}
	typesafe := systemone.New("typesafe", spec, http.Header{"Authorization": {"Bearer " + key}}, &http.Client{})
	return router.New(map[string]provider.Provider{"typesafe": typesafe}, []string{broutRoute}, broutTimeout, broutClock{d.clock})
}

type broutClock struct{ clock *stepclock.Clock }

func (c broutClock) Now() time.Time { return c.clock.Now() }

func (c broutClock) AfterFunc(d time.Duration, f func()) func() bool {
	return c.clock.AfterFunc(BroutAttemptTimer, d, f).Stop
}

var typeSafeKeyProbe = decision.Request{
	State: []byte(`"attn checks a TypeSafe key."`),
	Questions: map[string]decision.Question{"check": {Type: decision.Choice, Instructions: []byte(`"Does the text mention a key?"`),
		Choices: []decision.Option{{Name: "yes"}, {Name: "no"}}}},
}

func (d *Daemon) validateTypeSafeKey(key string) error {
	if key == "" {
		return nil
	}
	_, attempts, err := d.newBroutRouter(key).Decide(d.life.Context(), typeSafeKeyProbe)
	if err == nil {
		return nil
	}
	if failure, ok := errors.AsType[*decision.Error](err); ok && failure.Type == "unavailable" && lastAttempt(attempts).Status == 0 {
		return fmt.Errorf("TypeSafe did not answer: %v", broutError(err, attempts))
	}
	return fmt.Errorf("TypeSafe refused the key: %v", broutError(err, attempts))
}

func broutError(err error, attempts []router.Attempt) error {
	if last := lastAttempt(attempts); last.Error != "" {
		return errors.New(last.Error)
	}
	return err
}

func lastAttempt(attempts []router.Attempt) router.Attempt {
	if len(attempts) == 0 {
		return router.Attempt{}
	}
	return attempts[len(attempts)-1]
}
