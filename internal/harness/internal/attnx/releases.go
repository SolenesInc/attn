package attnx

import (
	"cmp"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	latestRelease    = "https://github.com/SolenesInc/attnx/releases/latest/download/attnx.json"
	latestReleaseEnv = "ATTN_ATTNX_LATEST_RELEASE"

	// releaseLimit is a tripwire on a GitHub that never answers. Receipt (2026-12-23): it answered such an address
	// in 0.03 to 0.47 s.
	releaseLimit = 10 * time.Second

	releaseCheckKind = "attnx_release_check"
	// Receipt (2026-12-23): one check is three requests, two of them redirects, and 13 KB in all.
	releaseCheckEvery = 6 * time.Hour
)

type release struct {
	chatdef.Download
	Protocol int `json:"protocol"`
}

type releases struct {
	mu    sync.Mutex
	known *chatdef.Download
}

func (r *releases) newest(ctx context.Context, lookAgain bool) (*chatdef.Download, error) {
	if known := r.last(); known != nil && !lookAgain {
		return known, nil
	}
	latest, err := lookUp(ctx, cmp.Or(os.Getenv(latestReleaseEnv), latestRelease))
	if err != nil {
		return nil, fmt.Errorf("look up the newest attnx: %w", err)
	}
	if latest.Protocol != protocolVersion {
		return nil, fmt.Errorf("attnx %s needs another version of attn", latest.Version)
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	r.known = &latest.Download
	return r.known, nil
}

func (r *releases) last() *chatdef.Download {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.known
}

func lookUp(ctx context.Context, address string) (release, error) {
	ctx, stop := context.WithTimeout(ctx, releaseLimit)
	defer stop()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, address, nil)
	if err != nil {
		return release{}, err
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return release{}, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return release{}, fmt.Errorf("%s answered %s", address, resp.Status)
	}
	var latest release
	if err := json.NewDecoder(resp.Body).Decode(&latest); err != nil {
		return release{}, fmt.Errorf("read %s: %w", address, err)
	}
	return latest, nil
}

func (h *Harness) Start(context.Context) error {
	h.host.RegisterCron(releaseCheckKind, releaseCheckEvery, true, h.keepNewest)
	return nil
}

func (h *Harness) keepNewest(ctx context.Context) error {
	if !h.Enabled() {
		return nil
	}
	moved, err := h.program.Update(ctx)
	if moved {
		h.host.InvalidateModels(h.def.ID(), harness.Chat, "")
	}
	return err
}

func (h *Harness) Install(ctx context.Context, cancel bool) (protocol.ChatInstallResult, error) {
	if err := h.Off(); err != nil {
		return protocol.ChatInstallResult{}, err
	}
	return h.program.Install(ctx, cancel, h.Provider)
}

func (h *Harness) Remove(context.Context) error {
	if err := h.Off(); err != nil {
		return err
	}
	return h.program.Remove()
}
