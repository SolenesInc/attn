package daemon

import (
	"errors"
	"os"

	"example.com/fixture/internal/daemon/internal/checkout"
	"example.com/fixture/internal/harness"
	"example.com/fixture/internal/protocol"
	"example.com/fixture/internal/ptybackend"
)

func refuseMissingInspection(inspection protocol.CheckoutInspection) error {
	if !inspection.Exists {
		return errors.New("directory does not exist")
	}
	return nil
}

func refuseFileInspection(inspection protocol.CheckoutInspection) bool {
	return inspection.IsDirectory
}

func refuseThroughAlias(session protocol.Session) error {
	stat := os.Stat
	if _, err := stat(session.Directory); os.IsNotExist(err) {
		return errors.New("directory does not exist")
	}
	return nil
}

func refuseStatOfSessionDirectory(session protocol.Session) error {
	dir := session.Directory
	if _, err := os.Stat(dir); os.IsNotExist(err) {
		return errors.New("directory does not exist")
	}
	return nil
}

func guessMissing(dir string, missing bool) harness.ConversationRef {
	return harness.ConversationRef{Dir: dir, DirMissing: missing}
}

func reuseCallerCwd(opts *ptybackend.SpawnOptions, cwd string) {
	opts.CWD = cwd
}

func statInspectedCwd(inspection protocol.CheckoutInspection) bool {
	_, err := os.Stat(inspection.Cwd)
	return err == nil
}

func statConversationDir(ref harness.ConversationRef) bool {
	_, err := os.Stat(ref.Dir)
	return err == nil
}

func statSpawnCwd(msg protocol.SpawnSessionMessage) bool {
	_, err := os.Stat(msg.Cwd)
	return err == nil
}

func statLaunchCwd(opts ptybackend.SpawnOptions) bool {
	_, err := os.Stat(opts.CWD)
	return err == nil
}

func spawnInCallerCwd(cwd string) ptybackend.SpawnOptions {
	return ptybackend.SpawnOptions{CWD: cwd}
}

func admitUnchecked(session protocol.Session) (checkout.Admission, error) {
	return checkout.AdmitRecorded("session-a", "", session.Directory)
}

func readyUnchecked(cwd string) checkout.Ready {
	return checkout.ChatDirectory(cwd)
}
