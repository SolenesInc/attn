package harness

import (
	"context"
	"fmt"
	"os"
	"path/filepath"

	"github.com/victorarias/attn/internal/protocol"
)

type ModelDiscoverer interface {
	DiscoverHarnessModels(context.Context, string, string) ([]protocol.HarnessModel, error)
}

func DiscoverModels(ctx context.Context, discoverer ModelDiscoverer, executable string) (Models, error) {
	cwd, err := os.MkdirTemp("", "attn-model-discovery-")
	if err != nil {
		return Models{}, err
	}
	defer os.RemoveAll(cwd)
	models, err := discoverer.DiscoverHarnessModels(ctx, executable, cwd)
	if err != nil {
		return Models{}, err
	}
	return Models{List: models, Detail: "Models reported by this harness. Catalog membership does not confirm account access."}, nil
}

// ExecutableStamp names the file an absolute executable path runs and its size and modification time, so an update
// that swaps the link target or rewrites the file gives a new stamp; it is empty when path names no file.
func ExecutableStamp(path string) string {
	if !filepath.IsAbs(path) {
		return ""
	}
	resolved, err := filepath.EvalSymlinks(path)
	if err != nil {
		return ""
	}
	info, err := os.Stat(resolved)
	if err != nil {
		return ""
	}
	return fmt.Sprintf("%s\x00%d\x00%d", resolved, info.Size(), info.ModTime().UnixNano())
}
