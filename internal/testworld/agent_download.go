package testworld

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
)

// AgentDownload fakes the server attn downloads a chat agent from: its archive holds program, which runs the world's
// fake of that agent.
type AgentDownload struct {
	t        testing.TB
	requests chan struct{}
	agent    string
	archive  map[string]any
	listing  string

	mu      sync.Mutex
	held    bool
	corrupt bool
}

// ServeAgentDownload points the daemon the world starts next at a download of agent from this machine's fake server.
func (w *World) ServeAgentDownload(agent, program string) *AgentDownload {
	w.T.Helper()
	archive := agentArchive(w.T, program, "#!/bin/sh\nexec '"+filepath.Join(w.Dir, "bin", program)+"' \"$@\"\n")
	d := &AgentDownload{t: w.T, requests: make(chan struct{}, 16)}
	server := httptest.NewServer(http.HandlerFunc(func(rw http.ResponseWriter, r *http.Request) {
		d.requests <- struct{}{}
		d.mu.Lock()
		held, corrupt := d.held, d.corrupt
		d.held, d.corrupt = false, false
		d.mu.Unlock()
		if held {
			<-r.Context().Done()
			return
		}
		body := archive
		if corrupt {
			body = append([]byte("not "), archive...)
		}
		_, _ = rw.Write(body)
	}))
	w.T.Cleanup(server.Close)
	sum := sha256.Sum256(archive)
	d.agent, d.listing = agent, filepath.Join(w.Dir, "agent-downloads.json")
	d.archive = map[string]any{agentPlatform(): map[string]string{
		"url": server.URL + "/" + program + ".tar.gz", "digest": "sha256:" + hex.EncodeToString(sum[:]),
	}}
	d.Publish("1.0.0")
	w.T.Setenv("ATTN_ACP_DOWNLOADS", d.listing)
	return d
}

// Publish makes version the one attn downloads of the agent from now on, with the same archive.
func (d *AgentDownload) Publish(version string) {
	d.t.Helper()
	data, err := json.Marshal(map[string]any{d.agent: map[string]any{"version": version, "archives": d.archive}})
	if err != nil {
		d.t.Fatal(err)
	}
	if err := os.WriteFile(d.listing, data, 0o600); err != nil {
		d.t.Fatal(err)
	}
}

// ServeNPM puts a fake npm on the machine's PATH, whose install puts program in its prefix's node_modules/.bin, running
// the world's fake of that agent. It answers the file each install's arguments land in, one to a line.
func (w *World) ServeNPM(program string) (args string) {
	w.T.Helper()
	args = filepath.Join(w.Dir, "npm-args")
	agent := filepath.Join(w.Dir, "bin", program)
	script := "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '" + args + "'\nprefix=\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = --prefix ]; then prefix=$2; shift; fi\n  shift\ndone\n" +
		"mkdir -p \"$prefix/node_modules/.bin\"\nprintf '#!/bin/sh\\nexec %s \"$@\"\\n' \"'" + agent + "'\" > \"$prefix/node_modules/.bin/" + program + "\"\nchmod +x \"$prefix/node_modules/.bin/" + program + "\"\n"
	if err := fakeagent.WriteExecutable(filepath.Join(w.Dir, "bin", "npm"), []byte(script), 0o755); err != nil {
		w.T.Fatal(err)
	}
	return args
}

const attnxReleaseEnv = "ATTN_ATTNX_LATEST_RELEASE"

// noAttnxRelease refuses the connection, so no world asks GitHub for attnx.
const noAttnxRelease = "http://127.0.0.1:1/attnx.json"

// AttnxReleaseEnv is what a program of AttnxReleases has in its environment: the version of its release.
const AttnxReleaseEnv = "FAKE_ATTNX_RELEASE"

// AttnxReleases fakes the releases of attnx on GitHub, whose programs run the world's fake attnx.
type AttnxReleases struct {
	t        testing.TB
	program  string
	address  string
	requests chan string

	mu       sync.Mutex
	manifest []byte
	archives map[string][]byte
}

// ServeAttnxReleases has the daemon the world starts next find version as the newest release of attnx.
func (w *World) ServeAttnxReleases(version string) *AttnxReleases {
	w.T.Helper()
	r := &AttnxReleases{t: w.T, program: filepath.Join(w.Dir, "bin", "attnx"), requests: make(chan string, 16), archives: map[string][]byte{}}
	server := httptest.NewServer(http.HandlerFunc(func(rw http.ResponseWriter, req *http.Request) {
		r.mu.Lock()
		body, isArchive := r.archives[req.URL.Path]
		if !isArchive {
			body = r.manifest
		}
		r.mu.Unlock()
		if _, err := rw.Write(body); err == nil && isArchive {
			r.requests <- strings.TrimSuffix(strings.TrimPrefix(req.URL.Path, "/"), ".tar.gz")
		}
	}))
	w.T.Cleanup(server.Close)
	r.address = server.URL
	w.T.Setenv(attnxReleaseEnv, server.URL+"/attnx.json")
	r.Publish(version, 1)
	return r
}

// Publish makes version the newest release, whose attnx speaks protocol.
func (r *AttnxReleases) Publish(version string, protocol int) {
	r.t.Helper()
	archive := agentArchive(r.t, "attnx", "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'attnx "+version+"'; exit; fi\n"+AttnxReleaseEnv+"="+version+" exec '"+r.program+"' \"$@\"\n")
	sum := sha256.Sum256(archive)
	path := "/" + version + ".tar.gz"
	manifest, err := json.Marshal(map[string]any{
		"version": version, "protocol": protocol,
		"archives": map[string]any{agentPlatform(): map[string]string{"url": r.address + path, "digest": "sha256:" + hex.EncodeToString(sum[:])}},
	})
	if err != nil {
		r.t.Fatal(err)
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	r.manifest, r.archives[path] = manifest, archive
}

// Corrupt has the archive of version no longer match its digest.
func (r *AttnxReleases) Corrupt(version string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	path := "/" + version + ".tar.gz"
	r.archives[path] = append([]byte("not "), r.archives[path]...)
}

// AwaitDownload waits until attn has downloaded an archive once more, and answers its version.
func (r *AttnxReleases) AwaitDownload() string {
	r.t.Helper()
	return <-r.requests
}

// LeaveOutAgent starts the daemon on a machine that has no agent where env names it.
func (w *World) LeaveOutAgent(env string) {
	w.T.Setenv(env, filepath.Join(w.Dir, "left-out", env))
}

// Hold keeps the next download open, sending nothing, until attn gives it up.
func (d *AgentDownload) Hold() {
	d.mu.Lock()
	defer d.mu.Unlock()
	d.held = true
}

// Corrupt makes the next download send bytes that do not match the archive's digest.
func (d *AgentDownload) Corrupt() {
	d.mu.Lock()
	defer d.mu.Unlock()
	d.corrupt = true
}

// AwaitRequest waits until attn has asked for the archive once more.
func (d *AgentDownload) AwaitRequest() {
	d.t.Helper()
	<-d.requests
}

func agentArchive(t testing.TB, program, script string) []byte {
	t.Helper()
	var buf bytes.Buffer
	gz := gzip.NewWriter(&buf)
	tw := tar.NewWriter(gz)
	if err := tw.WriteHeader(&tar.Header{Name: program, Mode: 0o755, Size: int64(len(script)), Typeflag: tar.TypeReg}); err != nil {
		t.Fatal(err)
	}
	if _, err := tw.Write([]byte(script)); err != nil {
		t.Fatal(err)
	}
	if err := tw.Close(); err != nil {
		t.Fatal(err)
	}
	if err := gz.Close(); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

func agentPlatform() string { return runtime.GOOS + "-" + runtime.GOARCH }
