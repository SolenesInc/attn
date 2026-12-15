package daemon

import (
	"os"

	"example.com/fixture/internal/daemon/internal/checkout"
	"example.com/fixture/internal/harness"
	"example.com/fixture/internal/protocol"
	"example.com/fixture/internal/ptybackend"
)

func browse(path string) bool {
	_, err := os.Stat(path)
	return err == nil
}

func reopenRef(inspection protocol.CheckoutInspection) harness.ConversationRef {
	directory := checkout.Decide(inspection, nil)
	return harness.ConversationRef{Dir: inspection.Cwd, DirMissing: directory.Missing()}
}

func prepare(dir checkout.Ready, opts *ptybackend.SpawnOptions) error {
	cwd, err := dir.Path()
	if err != nil {
		return err
	}
	opts.CWD = cwd
	return nil
}

func prepareDirectly(dir checkout.Ready, opts *ptybackend.SpawnOptions) (err error) {
	opts.CWD, err = dir.Path()
	return err
}

func describe(dir checkout.Ready) (ptybackend.SpawnOptions, error) {
	cwd, err := dir.Path()
	return ptybackend.SpawnOptions{CWD: cwd}, err
}
