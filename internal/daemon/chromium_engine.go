package daemon

import (
	"errors"
	"sync"

	"github.com/victorarias/attn/internal/chromium"
	"github.com/victorarias/attn/internal/setting"
)

const (
	chromiumDownloading = "downloading"
	chromiumReady       = "ready"
	chromiumUnavailable = "unavailable"
)

type chromiumEngine struct {
	mu    sync.Mutex
	state string
}

// followChromiumSetting downloads the Chromium engine while browser_chromium_enabled is on and this machine lacks the
// engine attn pins. Turning the setting off keeps the engine.
func (d *Daemon) followChromiumSetting() {
	if !d.on(setting.BrowserChromiumEnabled) {
		return
	}
	e := &d.chromiumEngine
	e.mu.Lock()
	if e.state == chromiumDownloading {
		e.mu.Unlock()
		return
	}
	ready, err := chromium.Ready(d.dataRoot)
	state := chromiumDownloading
	switch {
	case errors.Is(err, chromium.ErrNoEngine):
		state = chromiumUnavailable
	case err != nil:
		state = "failed: " + err.Error()
	case ready:
		state = chromiumReady
	}
	changed := e.state != state
	e.state = state
	e.mu.Unlock()
	if state == chromiumDownloading {
		d.life.Go("chromiumEngine", d.downloadChromium)
	}
	if changed {
		d.publishFact(FactSettingChanged, setting.BrowserChromiumEngine.Key, nil)
	}
}

func (d *Daemon) downloadChromium() {
	state := chromiumReady
	if err := chromium.Install(d.life.Context(), d.dataRoot); err != nil {
		state = "failed: " + err.Error()
	}
	d.logf("chromium engine: %s", state)
	e := &d.chromiumEngine
	e.mu.Lock()
	e.state = state
	e.mu.Unlock()
	d.publishFact(FactSettingChanged, setting.BrowserChromiumEngine.Key, nil)
}

func (d *Daemon) chromiumEngineState() string {
	e := &d.chromiumEngine
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.state
}
