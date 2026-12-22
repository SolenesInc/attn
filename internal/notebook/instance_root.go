package notebook

import (
	"fmt"
	"os"
	"path/filepath"

	"github.com/victorarias/attn/internal/config"
)

func InstanceRoot() (string, error) {
	if root := config.HarnessNotebookRoot(); root != "" {
		return root, nil
	}
	foreign, err := config.DataDirIsForeign()
	if err != nil {
		return "", fmt.Errorf("compare the data folder with the instance's own: %w", err)
	}
	if foreign {
		return filepath.Join(config.DataDir(), "notebook"), nil
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return "", fmt.Errorf("resolve home directory: %w", err)
	}
	return DefaultRoot(home, config.Instance()), nil
}
