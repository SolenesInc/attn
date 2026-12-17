package testworld

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"sync/atomic"
	"testing"
)

// ChromiumFrameworkFile is the one file in the engine a world's fake server serves, which reads "engine".
const ChromiumFrameworkFile = "Chromium Embedded Framework.framework/Chromium Embedded Framework"

// ChromiumEngineDownload fakes the server attn downloads the Chromium engine from.
type ChromiumEngineDownload struct {
	t        testing.TB
	lock     string
	url      string
	digest   string
	requests atomic.Int64
	corrupt  atomic.Bool
	held     atomic.Bool
}

// ServeChromiumEngine points the daemon the world starts next at a Chromium engine on this machine's fake server, which
// attn pins at version 1.0.0.
func (w *World) ServeChromiumEngine() *ChromiumEngineDownload {
	w.T.Helper()
	archive := agentArchive(w.T, "cef_binary/Release/"+ChromiumFrameworkFile, "engine")
	e := &ChromiumEngineDownload{t: w.T, lock: filepath.Join(w.Dir, "chromium-engine.lock")}
	server := httptest.NewServer(http.HandlerFunc(func(rw http.ResponseWriter, r *http.Request) {
		e.requests.Add(1)
		if e.held.Load() {
			<-r.Context().Done()
			return
		}
		body := archive
		if e.corrupt.Swap(false) {
			body = append([]byte("not "), archive...)
		}
		_, _ = rw.Write(body)
	}))
	w.T.Cleanup(server.Close)
	sum := sha256.Sum256(archive)
	e.url, e.digest = server.URL+"/engine.tar.gz", hex.EncodeToString(sum[:])
	e.Publish("1.0.0")
	w.T.Setenv("ATTN_CHROMIUM_ENGINE_LOCK", e.lock)
	return e
}

// Publish makes version the engine attn pins from now on, with the same archive.
func (e *ChromiumEngineDownload) Publish(version string) {
	e.t.Helper()
	platform := runtime.GOOS + "_" + runtime.GOARCH
	lock := fmt.Sprintf("version=%s\nurl_%s=%s\nsha256_%s=%s\nframework_%s=cef_binary/Release/%s\n",
		version, platform, e.url, platform, e.digest, platform, filepath.Dir(ChromiumFrameworkFile))
	if err := os.WriteFile(e.lock, []byte(lock), 0o600); err != nil {
		e.t.Fatal(err)
	}
}

// Corrupt makes the next download send bytes that do not match the engine's digest.
func (e *ChromiumEngineDownload) Corrupt() { e.corrupt.Store(true) }

// Hold keeps every download open, sending nothing, until Release or until attn gives it up.
func (e *ChromiumEngineDownload) Hold() { e.held.Store(true) }

// Release lets downloads through again.
func (e *ChromiumEngineDownload) Release() { e.held.Store(false) }

// Requests counts the times attn asked for the engine.
func (e *ChromiumEngineDownload) Requests() int64 { return e.requests.Load() }
