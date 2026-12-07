package daemon

import (
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"syscall"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/garden"
	seedEvents "github.com/victorarias/attn/internal/garden/events"
	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
	"golang.org/x/sys/unix"
)

const seedFileTransferVersion = 1

const (
	seedTransferStaged    = "staged"
	seedTransferInstalled = "installed"
	seedTransferComplete  = "complete"
)

type seedFileTransferReceipt struct {
	Version             int                    `json:"version"`
	ID                  string                 `json:"id"`
	EventSource         string                 `json:"event_source,omitempty"`
	ReplacesEventSource string                 `json:"replaces_event_source,omitempty"`
	SeedID              string                 `json:"seed_id"`
	Operation           string                 `json:"operation"`
	Source              string                 `json:"source"`
	Destination         string                 `json:"destination"`
	Filename            string                 `json:"filename"`
	Hash                string                 `json:"hash"`
	Size                int64                  `json:"size"`
	ModTimeNS           int64                  `json:"mod_time_ns"`
	Device              uint64                 `json:"device"`
	Inode               uint64                 `json:"inode"`
	Stage               string                 `json:"stage,omitempty"`
	State               string                 `json:"state"`
	Legacy              *garden.LinkedDocument `json:"legacy,omitempty"`
	Replaces            bool                   `json:"replaces,omitempty"`
	UpdatedAt           time.Time              `json:"updated_at"`
}

func (r seedFileTransferReceipt) eventSource() string {
	if source := strings.TrimSpace(r.EventSource); source != "" {
		return source
	}
	return r.ID
}

type stagedSeedFile struct {
	path      string
	hash      string
	size      int64
	modTimeNS int64
	device    uint64
	inode     uint64
}

var seedFileImageTypes = map[string]string{
	".bmp":  "image/bmp",
	".gif":  "image/gif",
	".jpeg": "image/jpeg",
	".jpg":  "image/jpeg",
	".png":  "image/png",
	".tif":  "image/tiff",
	".tiff": "image/tiff",
	".webp": "image/webp",
}

var seedFileLinkExtensions = map[string]struct{}{
	".bmp": {}, ".gif": {}, ".jpeg": {}, ".jpg": {}, ".markdown": {},
	".md": {}, ".pdf": {}, ".png": {}, ".rst": {}, ".text": {},
	".tif": {}, ".tiff": {}, ".txt": {}, ".webp": {},
}

func seedFileSeedFromNotebookPath(raw string) (string, bool) {
	parts := strings.Split(filepath.ToSlash(filepath.Clean(raw)), "/")
	if len(parts) != 3 || parts[0] != "seeds" || strings.HasPrefix(parts[2], ".") {
		return "", false
	}
	if err := garden.ValidateID(parts[1]); err != nil {
		return "", false
	}
	if _, err := seedFileName(parts[2]); err != nil {
		return "", false
	}
	return parts[1], true
}

func seedFileName(raw string) (string, error) {
	if raw == "" {
		return "", errors.New("a seed file name is required")
	}
	if raw == "." || raw == ".." || strings.HasPrefix(raw, ".") ||
		strings.ContainsAny(raw, `/\\`) || filepath.Base(raw) != raw {
		return "", fmt.Errorf("%q is not the name of a visible file directly in the seed's folder", raw)
	}
	return raw, nil
}

func seedFileTargetFilename(raw string) (string, error) {
	trimmed := strings.TrimSpace(raw)
	if strings.ContainsAny(trimmed, "?#") {
		return "", fmt.Errorf("%q is not an encoded seed file target", raw)
	}
	decoded, err := url.PathUnescape(trimmed)
	if err != nil {
		return "", fmt.Errorf("decode seed file name %q: %w", raw, err)
	}
	return seedFileName(decoded)
}

func seedFileRelativeTarget(filename string) string {
	return url.PathEscape(filename)
}

func (d *Daemon) seedFileDir(seedID string, create bool) (string, string, error) {
	root, err := d.seedNotebookRoot(seedID)
	if err != nil {
		return "", "", err
	}
	return d.seedFileDirIn(root, seedID, create)
}

func (d *Daemon) seedNotebookRoot(seedID string) (string, error) {
	seed, _, err := d.readSeed(seedID)
	if err != nil {
		return "", err
	}
	return d.seedProfileNotebookRoot(seed)
}

func (d *Daemon) seedProfileNotebookRoot(seed garden.Seed) (string, error) {
	profileID, err := d.seedBirthProfile(seed)
	if err != nil {
		return "", err
	}
	return d.notebookRoot(profileID)
}

func (d *Daemon) seedFileDirIn(root, seedID string, create bool) (string, string, error) {
	if err := garden.ValidateID(seedID); err != nil {
		return "", "", err
	}
	if strings.TrimSpace(root) == "" {
		return "", "", errors.New("notebook is not configured")
	}
	dir := notebook.SeedFilesDir(root, seedID)
	if create {
		rootInfo, statErr := os.Lstat(root)
		if statErr != nil || rootInfo.Mode()&os.ModeSymlink != 0 || !rootInfo.IsDir() {
			if statErr == nil {
				statErr = errors.New("not a real directory")
			}
			return "", "", fmt.Errorf("notebook root %q: %w", root, statErr)
		}
		for _, candidate := range []string{filepath.Dir(dir), dir} {
			if err := os.Mkdir(candidate, 0o755); err != nil && !os.IsExist(err) {
				return "", "", fmt.Errorf("create the seed's folder: %w", err)
			}
			info, err := os.Lstat(candidate)
			if err != nil || info.Mode()&os.ModeSymlink != 0 || !info.IsDir() {
				if err == nil {
					err = errors.New("not a real directory")
				}
				return "", "", fmt.Errorf("seed folder %q: %w", candidate, err)
			}
		}
	}
	for _, candidate := range []string{filepath.Dir(dir), dir} {
		info, statErr := os.Lstat(candidate)
		if os.IsNotExist(statErr) && !create {
			continue
		}
		if statErr != nil {
			return "", "", statErr
		}
		if info.Mode()&os.ModeSymlink != 0 || !info.IsDir() {
			return "", "", fmt.Errorf("seed folder %q is not a real directory", candidate)
		}
	}
	d.ensureNotebookWatcher(root)
	return root, dir, nil
}

func (d *Daemon) seedFiles(seedID string) ([]protocol.SeedFile, error) {
	_, dir, err := d.seedFileDir(seedID, false)
	if err != nil {
		if os.IsNotExist(err) {
			return []protocol.SeedFile{}, nil
		}
		return nil, err
	}
	entries, err := os.ReadDir(dir)
	if os.IsNotExist(err) {
		return []protocol.SeedFile{}, nil
	}
	if err != nil {
		return nil, err
	}
	files := make([]protocol.SeedFile, 0, len(entries))
	for _, entry := range entries {
		name := entry.Name()
		if _, err := seedFileName(name); err != nil || entry.Type()&os.ModeSymlink != 0 {
			continue
		}
		info, infoErr := entry.Info()
		if infoErr != nil || !info.Mode().IsRegular() {
			continue
		}
		files = append(files, protocol.SeedFile{
			Filename:       name,
			RelativeTarget: seedFileRelativeTarget(name),
			Size:           int(info.Size()),
			ModifiedAt:     info.ModTime().UTC().Format(time.RFC3339Nano),
		})
	}
	sort.Slice(files, func(i, j int) bool { return files[i].Filename < files[j].Filename })
	return files, nil
}

type observedSeedFile struct {
	Filename       string `json:"filename"`
	RelativeTarget string `json:"relative_target"`
	Size           int64  `json:"size"`
	ModifiedNS     int64  `json:"modified_ns"`
	ChangedNS      int64  `json:"changed_ns"`
	Inode          uint64 `json:"inode"`
}

func (d *Daemon) observedSeedFiles(seedID string) ([]observedSeedFile, error) {
	files, err := d.seedFiles(seedID)
	if err != nil || len(files) == 0 {
		return []observedSeedFile{}, err
	}
	_, dir, err := d.seedFileDir(seedID, false)
	if err != nil {
		return nil, err
	}
	observed := make([]observedSeedFile, 0, len(files))
	for _, file := range files {
		var stat unix.Stat_t
		statErr := unix.Lstat(filepath.Join(dir, file.Filename), &stat)
		if errors.Is(statErr, unix.ENOENT) {
			continue
		}
		if statErr != nil {
			return nil, fmt.Errorf("stat seed file %q for observation: %w", file.Filename, statErr)
		}
		if stat.Mode&unix.S_IFMT != unix.S_IFREG {
			continue
		}
		observed = append(observed, observedSeedFile{
			Filename: file.Filename, RelativeTarget: file.RelativeTarget,
			Size: stat.Size, ModifiedNS: stat.Mtim.Nano(), ChangedNS: stat.Ctim.Nano(),
			Inode: uint64(stat.Ino),
		})
	}
	return observed, nil
}

func (d *Daemon) seedFileObservationChecksum(seedID string) (string, error) {
	files, err := d.observedSeedFiles(seedID)
	if err != nil {
		return "", err
	}
	snapshot, err := json.Marshal(files)
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(snapshot)
	return hex.EncodeToString(sum[:]), nil
}

func (d *Daemon) recordObservedSeedFiles(seedID string) error {
	d.seedFileMu.Lock()
	defer d.seedFileMu.Unlock()
	checksum, err := d.seedFileObservationChecksum(seedID)
	if err != nil {
		return err
	}
	occurrence, err := seedEvents.Occur(
		gardenSeedEventModel(), gardenSeedEventVocabulary().FileChanged, seedID,
		seedEvents.CausePayload{CausedBy: who.Attn().String()},
	)
	if err != nil {
		return err
	}
	log, err := d.seedChangeLog(seedChange{events: plainSeedEvents(occurrence)})
	if err != nil {
		return err
	}
	seq, changed, err := d.store.AppendGardenSeedFileObservation(
		checksum, log.events[0], time.Now(),
	)
	if err != nil {
		return err
	}
	if changed {
		d.announceGardenCommit([]int64{seq})
	}
	return nil
}

func (d *Daemon) reconcileSeedFileObservations() error {
	read, err := d.readGarden()
	if err != nil {
		return err
	}
	observed, err := d.store.GardenSeedsWithFileObservation()
	if err != nil {
		return fmt.Errorf("read seed file observations: %w", err)
	}
	var reconciliationErrors []error
	for _, seed := range read.seeds {
		root, err := d.seedProfileNotebookRoot(seed)
		if err != nil {
			reconciliationErrors = append(reconciliationErrors, fmt.Errorf("resolve the Notebook of %s: %w", seed.ID, err))
			continue
		}
		dir := notebook.SeedFilesDir(root, seed.ID)
		info, statErr := os.Lstat(dir)
		if os.IsNotExist(statErr) {
			if !observed[seed.ID] {
				continue
			}
			if err := d.recordObservedSeedFiles(seed.ID); err != nil {
				reconciliationErrors = append(reconciliationErrors, fmt.Errorf("reconcile removed seed files for %s: %w", seed.ID, err))
			}
			continue
		}
		if statErr != nil {
			reconciliationErrors = append(reconciliationErrors, fmt.Errorf("inspect seed files for %s: %w", seed.ID, statErr))
			continue
		}
		if info.Mode()&os.ModeSymlink != 0 || !info.IsDir() {
			reconciliationErrors = append(reconciliationErrors, fmt.Errorf("seed folder %q is not a real directory", dir))
			continue
		}
		if err := d.recordObservedSeedFiles(seed.ID); err != nil {
			reconciliationErrors = append(reconciliationErrors, fmt.Errorf("reconcile seed files for %s: %w", seed.ID, err))
		}
	}
	return errors.Join(reconciliationErrors...)
}

func (d *Daemon) seedFileReferences(seedID string) []protocol.SeedLinkedDocument {
	notes, err := d.readNotesDomain(seedID)
	if err != nil {
		d.logf("garden: reading the linked documents of %s: %v", seedID, err)
		return []protocol.SeedLinkedDocument{}
	}
	current := garden.CurrentLinkedDocuments(notes)
	out := make([]protocol.SeedLinkedDocument, 0, len(current))
	for _, document := range current {
		out = append(out, *linkedDocumentToProtocol(document))
	}
	return out
}

func (d *Daemon) handleSeedFileTransferWS(client *wsClient, msg *protocol.SeedFileTransferMessage) {
	requestID := protocol.Deref(msg.RequestID)
	result, err := d.submitSeedFileTransfer(d.life.Context(), msg, client.caller)
	reply := protocol.SeedFileTransferResultMessage{
		Event: protocol.EventSeedFileTransferResult, RequestID: requestID,
		Success: err == nil, Result: result,
	}
	if err != nil {
		reply.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, reply)
}

func (d *Daemon) submitSeedFileTransfer(ctx context.Context, msg *protocol.SeedFileTransferMessage, by who.Actor) (*protocol.SeedFileTransferResult, error) {
	transferred, err := d.carrySeedFile(ctx, msg, nil)
	if err != nil {
		return nil, err
	}
	return d.observeSeedFileTransfer(msg, transferred, by)
}

func (d *Daemon) carrySeedFile(ctx context.Context, msg *protocol.SeedFileTransferMessage, heldHash *string) (*seedFileMachineTransfer, error) {
	seedID := strings.TrimSpace(msg.SeedID)
	if _, _, err := d.readSeed(seedID); err != nil {
		return nil, err
	}
	origin, remote := OriginOf(ctx)
	if remote && msg.SourceSessionID != nil && d.sessionHost(*msg.SourceSessionID) != origin.Host {
		return nil, fmt.Errorf("session %s does not run on %s", *msg.SourceSessionID, origin.Name)
	}
	if host := protocol.Deref(msg.Host); !remote && host != "" && host != d.store.MachineID() {
		conn, name, err := d.outpostConn(host)
		if err != nil {
			return nil, err
		}
		origin, remote = Origin{Host: host, Name: name, bridge: conn}, true
	}
	here := protocol.SeedFileTransferHereMessage{Cmd: protocol.CmdSeedFileTransferHere, Transfer: *msg, HeldHash: heldHash}
	if remote {
		folder, _, err := d.seedNotebookFolder(seedID)
		if err != nil {
			return nil, err
		}
		here.Host, here.NotebookFolder = origin.Host, &folder
	}
	transferred, err := Call[*seedFileMachineTransfer](ctx, d.router(), here)
	if err != nil {
		return nil, err
	}
	if remote && transferred.Receipt != nil {
		if err := d.waitForNotebookSeedFile(ctx, origin, transferred.Receipt); err != nil {
			return nil, err
		}
	}
	return transferred, nil
}

func (d *Daemon) transferSeedFileHere(_ context.Context, msg protocol.SeedFileTransferHereMessage) (*seedFileMachineTransfer, error) {
	var root string
	var err error
	if msg.NotebookFolder != nil {
		root, err = d.outpostNotebookCopy(*msg.NotebookFolder)
	} else {
		root, err = d.seedNotebookRoot(msg.Transfer.SeedID)
	}
	if err != nil {
		return nil, err
	}
	return d.transferSeedFile(&msg.Transfer, root, msg.HeldHash)
}

type seedFileMachineTransfer struct {
	Result       *protocol.SeedFileTransferResult
	Receipt      *seedFileTransferReceipt
	WouldReplace bool
}

func (d *Daemon) transferSeedFile(msg *protocol.SeedFileTransferMessage, root string, heldHash *string) (*seedFileMachineTransfer, error) {
	seedID := strings.TrimSpace(msg.SeedID)
	operation := strings.TrimSpace(strings.ToLower(msg.Operation))
	if operation != "move" && operation != "copy" && operation != "detach" {
		return nil, fmt.Errorf("seed file operation %q is not move, copy, or detach", msg.Operation)
	}

	var source, destination, filename string
	var dir string
	var err error
	if operation == "detach" {
		_, dir, err = d.seedFileDirIn(root, seedID, false)
		if err != nil {
			return nil, err
		}
		filename, err = seedFileName(protocol.Deref(msg.Filename))
		if err != nil {
			return nil, err
		}
		source = filepath.Join(dir, filename)
		destination, err = absoluteTransferPath(protocol.Deref(msg.DestinationPath), "detach destination")
		if err != nil {
			return nil, err
		}
		if withinSeedFileDir(dir, destination) {
			return nil, fmt.Errorf("detach destination %q is still inside this seed's folder", destination)
		}
		if msg.SourcePath != nil || msg.LegacyReference != nil {
			return nil, errors.New("detach accepts a filename and destination, not a source path or legacy reference")
		}
	} else {
		source, err = absoluteTransferPath(protocol.Deref(msg.SourcePath), "seed file source")
		if err != nil {
			return nil, err
		}
		filename = protocol.Deref(msg.Filename)
		if filename == "" {
			filename = filepath.Base(source)
		}
		filename, err = seedFileName(filename)
		if err != nil {
			return nil, err
		}
		if msg.DestinationPath != nil {
			return nil, errors.New("move and copy choose the seed-owned destination; --to belongs to detach")
		}
		dir = notebook.SeedFilesDir(root, seedID)
		destination = filepath.Join(dir, filename)
		resumable, _, receiptErr := resumableSeedFileTransfer(root, seedID, operation, source, destination)
		if receiptErr != nil {
			return nil, receiptErr
		}
		recovering := resumable != nil
		if !recovering {
			if err := validateSeedFileSource(source); err != nil {
				return nil, err
			}
			if operation == "move" {
				tracked, display, trackErr := d.gitTrackedSource(source)
				if trackErr != nil {
					return nil, trackErr
				}
				if tracked {
					return nil, errors.New(trackedSeedFileMoveRefusal(display))
				}
			}
		}
		_, dir, err = d.seedFileDirIn(root, seedID, !recovering)
		if err != nil {
			return nil, err
		}
		destination = filepath.Join(dir, filename)
	}

	var legacy *garden.LinkedDocument
	if msg.LegacyReference != nil {
		if operation == "detach" {
			return nil, errors.New("a legacy reference can only be brought into the seed with move or copy")
		}
		validated, validateErr := garden.ValidateLinkedDocument(*linkedDocumentFromProtocol(msg.LegacyReference))
		if validateErr != nil {
			return nil, validateErr
		}
		legacy = &validated
	}

	d.seedFileMu.Lock()
	defer d.seedFileMu.Unlock()
	if heldHash != nil {
		kept, err := keepHeldFile(source, destination, *heldHash)
		if kept != nil || err != nil {
			return kept, err
		}
	}
	receipt, outcome, err := d.runSeedFileTransfer(root, seedID, operation, source, destination, filename, legacy)
	if err != nil {
		return nil, err
	}
	file := protocol.SeedFile{
		Filename: filename, RelativeTarget: seedFileRelativeTarget(filename), Size: int(receipt.Size),
		ModifiedAt: time.Unix(0, receipt.ModTimeNS).UTC().Format(time.RFC3339Nano),
	}
	result := &protocol.SeedFileTransferResult{
		OperationID: receipt.ID, SeedID: seedID, Operation: operation, SourcePath: source,
		DestinationPath: destination, RelativeTarget: seedFileRelativeTarget(filename),
		Recovered: outcome.recovered,
	}
	if outcome.replaced {
		result.Replaced = protocol.Ptr(true)
	}
	if operation != "detach" {
		result.File = &file
	}
	changed := filepath.ToSlash(filepath.Join("seeds", seedID, filename))
	d.broadcastFsChanged(root, originAgent, changed)
	return &seedFileMachineTransfer{Result: result, Receipt: receipt}, nil
}

func keepHeldFile(source, destination, homeHash string) (*seedFileMachineTransfer, error) {
	sourceHash, err := hashRegularFile(source)
	if err != nil {
		return nil, err
	}
	hereHash, err := hashRegularFile(destination)
	if err != nil && !os.IsNotExist(err) {
		return nil, err
	}
	for _, held := range []string{homeHash, hereHash} {
		if held != "" && held != sourceHash {
			return &seedFileMachineTransfer{WouldReplace: true}, nil
		}
	}
	if homeHash != "" {
		return &seedFileMachineTransfer{}, nil
	}
	return nil, nil
}

func (d *Daemon) observeSeedFileTransfer(msg *protocol.SeedFileTransferMessage, transferred *seedFileMachineTransfer, by who.Actor) (*protocol.SeedFileTransferResult, error) {
	receipt, result := transferred.Receipt, transferred.Result
	seedID := receipt.SeedID
	d.seedFileMu.Lock()
	defer d.seedFileMu.Unlock()
	if receipt.Legacy != nil {
		if err := d.detachLegacyLinkedDocument(seedID, protocol.Deref(msg.SourceSessionID), by, *receipt.Legacy); err != nil {
			return nil, fmt.Errorf("seed file transferred but linked file is still associated: %w; run the same command again", err)
		}
	}
	changedEvent, err := seedEvents.Occur(
		gardenSeedEventModel(), gardenSeedEventVocabulary().FileChanged, seedID,
		seedEvents.CausePayload{CausedBySessionID: protocol.Deref(msg.SourceSessionID), CausedBy: by.String()},
	)
	if err != nil {
		return nil, err
	}
	checksum, err := d.seedFileObservationChecksum(seedID)
	if err != nil {
		return nil, fmt.Errorf("seed file transfer %s is complete but its Garden observation is pending; retry the same command: %w", receipt.ID, err)
	}
	log, err := d.seedChangeLog(seedChange{events: plainSeedEvents(changedEvent)})
	if err != nil {
		return nil, err
	}
	seq, inserted, err := d.store.AppendGardenSeedFileTransferObservation(
		receipt.eventSource(), receipt.ReplacesEventSource, checksum, log.events[0], time.Now(),
	)
	if err != nil {
		return nil, fmt.Errorf("seed file transfer %s is complete but its Garden event is pending; retry the same command: %w", receipt.ID, err)
	}
	if inserted {
		d.announceGardenCommit([]int64{seq})
	}
	return result, nil
}

func trackedSeedFileMoveRefusal(display string) string {
	return display + " is tracked by Git. Make the file untracked in Git first, then run this command again. Use --copy if it should remain tracked."
}

func withinSeedFileDir(dir, candidate string) bool {
	rel, err := filepath.Rel(dir, candidate)
	return err == nil && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator))
}

func absoluteTransferPath(raw, label string) (string, error) {
	if raw == "" {
		return "", fmt.Errorf("%s is required", label)
	}
	if !filepath.IsAbs(raw) {
		return "", fmt.Errorf("%s %q must be absolute so the daemon resolves the intended file", label, raw)
	}
	return filepath.Clean(raw), nil
}

func transferReceiptID(seedID, operation, source, destination string) string {
	sum := sha256.Sum256([]byte(strings.Join([]string{seedID, operation, source, destination}, "\x00")))
	return hex.EncodeToString(sum[:])
}

func resumableSeedFileTransfer(root, seedID, operation, source, destination string) (resumable, superseded *seedFileTransferReceipt, err error) {
	id := transferReceiptID(seedID, operation, source, destination)
	receipt, found, err := readSeedTransferReceipt(root, id)
	if err != nil || !found {
		return nil, nil, err
	}
	if receipt.SeedID != seedID || receipt.Operation != operation || receipt.Source != source || receipt.Destination != destination {
		return nil, nil, fmt.Errorf("transfer receipt %s does not match this operation", id)
	}
	if transferSuperseded(receipt) {
		return nil, receipt, nil
	}
	return receipt, nil, nil
}

func transferSuperseded(receipt *seedFileTransferReceipt) bool {
	if receipt.State == seedTransferComplete && completedTransferDestinationMissing(receipt) {
		return true
	}
	if receipt.Operation == "detach" {
		return false
	}
	if _, err := os.Lstat(receipt.Source); os.IsNotExist(err) {
		return false
	}
	if receipt.State == seedTransferComplete && receipt.Operation == "move" {
		return true
	}
	if !fileHolds(receipt.Source, receipt.Hash) {
		return true
	}
	return receipt.State != seedTransferStaged && !fileHolds(receipt.Destination, receipt.Hash)
}

func fileHolds(path, hash string) bool {
	got, err := hashRegularFile(path)
	return err == nil && got == hash
}

type seedFileTransferOutcome struct {
	recovered bool
	replaced  bool
}

func (d *Daemon) runSeedFileTransfer(root, seedID, operation, source, destination, filename string, legacy *garden.LinkedDocument) (*seedFileTransferReceipt, seedFileTransferOutcome, error) {
	receipt, superseded, err := resumableSeedFileTransfer(root, seedID, operation, source, destination)
	if err != nil {
		return nil, seedFileTransferOutcome{}, err
	}
	resumed := receipt != nil
	if resumed && receipt.State == seedTransferComplete {
		if err := verifyCompletedDetach(receipt); err != nil {
			return nil, seedFileTransferOutcome{}, err
		}
		return receipt, seedFileTransferOutcome{recovered: true}, nil
	}
	if !resumed {
		if receipt, err = stageSeedFileTransfer(root, seedID, operation, source, destination, filename, superseded, legacy); err != nil {
			return nil, seedFileTransferOutcome{}, err
		}
	}
	if receipt.State == seedTransferStaged {
		if err := installSeedFileStage(receipt); err != nil {
			return nil, seedFileTransferOutcome{}, err
		}
		receipt.State = seedTransferInstalled
		receipt.Stage = ""
		if err := writeSeedTransferReceipt(root, receipt); err != nil {
			return nil, seedFileTransferOutcome{}, err
		}
		crashpoint.At(crashAfterSeedFileInstalled)
	}
	if receipt.State != seedTransferInstalled {
		return nil, seedFileTransferOutcome{}, fmt.Errorf("transfer receipt %s has unknown state %q", receipt.ID, receipt.State)
	}
	if operation != "copy" {
		if err := removeUnchangedTransferSource(receipt); err != nil {
			return nil, seedFileTransferOutcome{}, err
		}
	}
	receipt.State = seedTransferComplete
	if err := writeSeedTransferReceipt(root, receipt); err != nil {
		return nil, seedFileTransferOutcome{}, err
	}
	return receipt, seedFileTransferOutcome{recovered: resumed, replaced: receipt.Replaces}, nil
}

func stageSeedFileTransfer(root, seedID, operation, source, destination, filename string, superseded *seedFileTransferReceipt, legacy *garden.LinkedDocument) (*seedFileTransferReceipt, error) {
	if operation == "detach" {
		if _, err := os.Lstat(destination); err == nil {
			return nil, fmt.Errorf("destination %q already exists; choose another path", destination)
		} else if !os.IsNotExist(err) {
			return nil, err
		}
	}
	replacesEventSource := ""
	if superseded != nil {
		replacesEventSource = superseded.eventSource()
	}
	_, statErr := os.Lstat(destination)
	staged, err := stageSeedFile(source, filepath.Dir(destination))
	if err != nil {
		return nil, err
	}
	receipt := &seedFileTransferReceipt{
		Version: seedFileTransferVersion, ID: transferReceiptID(seedID, operation, source, destination), EventSource: uuid.NewString(), ReplacesEventSource: replacesEventSource, SeedID: seedID,
		Operation: operation, Source: source, Destination: destination,
		Filename: filename, Hash: staged.hash, Size: staged.size,
		ModTimeNS: staged.modTimeNS, Device: staged.device, Inode: staged.inode,
		Stage: staged.path, State: seedTransferStaged, Legacy: legacy, Replaces: statErr == nil,
	}
	if err := writeSeedTransferReceipt(root, receipt); err != nil {
		_ = os.Remove(staged.path)
		return nil, err
	}
	if superseded != nil && superseded.Stage != "" {
		_ = os.Remove(superseded.Stage)
	}
	crashpoint.At(crashAfterSeedFileStaged)
	return receipt, nil
}

func stageSeedFile(source, destinationDir string) (stagedSeedFile, error) {
	before, err := os.Lstat(source)
	if err != nil {
		return stagedSeedFile{}, fmt.Errorf("inspect source %q: %w", source, err)
	}
	if before.Mode()&os.ModeSymlink != 0 || !before.Mode().IsRegular() {
		return stagedSeedFile{}, fmt.Errorf("%q is not a regular file", source)
	}
	if info, err := os.Stat(destinationDir); err != nil || !info.IsDir() {
		if err == nil {
			err = errors.New("not a directory")
		}
		return stagedSeedFile{}, fmt.Errorf("destination directory %q: %w", destinationDir, err)
	}
	in, openedInfo, err := openRegularNoFollow(source)
	if err != nil {
		return stagedSeedFile{}, err
	}
	defer in.Close()
	if !os.SameFile(before, openedInfo) {
		return stagedSeedFile{}, fmt.Errorf("source %q changed before it could be read", source)
	}
	stage, err := os.CreateTemp(destinationDir, ".seed-transfer-*")
	if err != nil {
		return stagedSeedFile{}, err
	}
	stagePath := stage.Name()
	removeStage := true
	defer func() {
		if removeStage {
			_ = os.Remove(stagePath)
		}
	}()
	hasher := sha256.New()
	n, copyErr := io.Copy(io.MultiWriter(stage, hasher), in)
	syncErr := stage.Sync()
	chmodErr := stage.Chmod(before.Mode().Perm())
	closeErr := stage.Close()
	if err := errors.Join(copyErr, syncErr, chmodErr, closeErr); err != nil {
		return stagedSeedFile{}, err
	}
	after, err := os.Lstat(source)
	if err != nil || !os.SameFile(before, after) || before.Size() != after.Size() || before.ModTime() != after.ModTime() || n != before.Size() {
		return stagedSeedFile{}, fmt.Errorf("source %q changed while it was being copied; nothing was installed", source)
	}
	device, inode := fileIdentity(before)
	removeStage = false
	return stagedSeedFile{
		path: stagePath, hash: hex.EncodeToString(hasher.Sum(nil)), size: n,
		modTimeNS: before.ModTime().UnixNano(), device: device, inode: inode,
	}, nil
}

func validateSeedFileSource(source string) error {
	info, err := os.Lstat(source)
	if err != nil {
		return fmt.Errorf("inspect source %q: %w", source, err)
	}
	if info.Mode()&os.ModeSymlink != 0 || !info.Mode().IsRegular() {
		return fmt.Errorf("%q is not a regular file", source)
	}
	return nil
}

func fileIdentity(info os.FileInfo) (uint64, uint64) {
	if stat, ok := info.Sys().(*syscall.Stat_t); ok {
		return uint64(stat.Dev), uint64(stat.Ino)
	}
	return 0, 0
}

func installSeedFileStage(receipt *seedFileTransferReceipt) error {
	if receipt.Stage == "" {
		return errors.New("staged transfer has no staging file")
	}
	if err := installStagedFile(receipt.Operation, receipt.Stage, receipt.Destination); err != nil {
		if !errors.Is(err, os.ErrExist) && !errors.Is(err, os.ErrNotExist) {
			return fmt.Errorf("install seed file: %w", err)
		}
		if !fileHolds(receipt.Destination, receipt.Hash) {
			return fmt.Errorf("destination %q already exists; choose another path", receipt.Destination)
		}
	}
	if err := syncDirectory(filepath.Dir(receipt.Destination)); err != nil {
		return fmt.Errorf("sync the seed's folder: %w", err)
	}
	if err := os.Remove(receipt.Stage); err != nil && !os.IsNotExist(err) {
		return fmt.Errorf("remove seed file staging file: %w", err)
	}
	return nil
}

func installStagedFile(operation, stage, destination string) error {
	if operation == "detach" {
		return renameWithoutReplacing(stage, destination)
	}
	return os.Rename(stage, destination)
}

func removeUnchangedTransferSource(receipt *seedFileTransferReceipt) error {
	info, err := os.Lstat(receipt.Source)
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		return err
	}
	if info.Mode()&os.ModeSymlink != 0 || !info.Mode().IsRegular() {
		return fmt.Errorf("destination is installed at %q, but source %q is no longer the same regular file; it was not removed", receipt.Destination, receipt.Source)
	}
	device, inode := fileIdentity(info)
	hash, hashErr := hashRegularFile(receipt.Source)
	if hashErr != nil || info.Size() != receipt.Size || info.ModTime().UnixNano() != receipt.ModTimeNS ||
		device != receipt.Device || inode != receipt.Inode || hash != receipt.Hash {
		return fmt.Errorf("destination is installed at %q, but source %q changed; the newer source was not removed", receipt.Destination, receipt.Source)
	}
	if err := os.Remove(receipt.Source); err != nil {
		return fmt.Errorf("destination is installed at %q, but source %q could not be removed: %w", receipt.Destination, receipt.Source, err)
	}
	if err := syncDirectory(filepath.Dir(receipt.Source)); err != nil {
		return fmt.Errorf("source removed, but its directory could not be synced: %w", err)
	}
	return nil
}

func verifyCompletedDetach(receipt *seedFileTransferReceipt) error {
	if receipt.Operation != "detach" {
		return nil
	}
	if !fileHolds(receipt.Destination, receipt.Hash) {
		return fmt.Errorf("completed transfer destination %q is missing or changed", receipt.Destination)
	}
	if _, err := os.Lstat(receipt.Source); os.IsNotExist(err) {
		return nil
	}
	return fmt.Errorf("transfer already completed at %q, but a file now exists again at source %q", receipt.Destination, receipt.Source)
}

func completedTransferDestinationMissing(receipt *seedFileTransferReceipt) bool {
	_, err := os.Lstat(receipt.Destination)
	return os.IsNotExist(err)
}

func hashRegularFile(path string) (string, error) {
	f, _, err := openRegularNoFollow(path)
	if err != nil {
		return "", err
	}
	defer f.Close()
	hasher := sha256.New()
	if _, err := io.Copy(hasher, f); err != nil {
		return "", err
	}
	return hex.EncodeToString(hasher.Sum(nil)), nil
}

func openRegularNoFollow(path string) (*os.File, os.FileInfo, error) {
	fd, err := unix.Open(path, unix.O_RDONLY|unix.O_CLOEXEC|unix.O_NOFOLLOW, 0)
	if err != nil {
		return nil, nil, err
	}
	f := os.NewFile(uintptr(fd), path)
	info, err := f.Stat()
	if err != nil {
		_ = f.Close()
		return nil, nil, err
	}
	if !info.Mode().IsRegular() {
		_ = f.Close()
		return nil, nil, fmt.Errorf("%q is not a regular file", path)
	}
	return f, info, nil
}

func seedTransferReceiptPath(root, id string) string {
	return filepath.Join(notebook.SeedFileTransfersDir(root), id+".json")
}

func readSeedTransferReceipt(root, id string) (*seedFileTransferReceipt, bool, error) {
	path := seedTransferReceiptPath(root, id)
	raw, err := os.ReadFile(path)
	if os.IsNotExist(err) {
		return nil, false, nil
	}
	if err != nil {
		return nil, false, err
	}
	var receipt seedFileTransferReceipt
	if err := json.Unmarshal(raw, &receipt); err != nil {
		return nil, false, fmt.Errorf("read transfer receipt %s: %w", id, err)
	}
	if receipt.Version != seedFileTransferVersion || receipt.ID != id {
		return nil, false, fmt.Errorf("transfer receipt %s has an unsupported identity or version", id)
	}
	return &receipt, true, nil
}

func writeSeedTransferReceipt(root string, receipt *seedFileTransferReceipt) error {
	dir := notebook.SeedFileTransfersDir(root)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return err
	}
	receipt.UpdatedAt = time.Now().UTC()
	tmp, err := os.CreateTemp(dir, ".receipt-*")
	if err != nil {
		return err
	}
	path := tmp.Name()
	remove := true
	defer func() {
		if remove {
			_ = os.Remove(path)
		}
	}()
	if err := tmp.Chmod(0o600); err != nil {
		_ = tmp.Close()
		return err
	}
	encodeErr := json.NewEncoder(tmp).Encode(receipt)
	syncErr := tmp.Sync()
	closeErr := tmp.Close()
	if err := errors.Join(encodeErr, syncErr, closeErr); err != nil {
		return err
	}
	if err := os.Rename(path, seedTransferReceiptPath(root, receipt.ID)); err != nil {
		return err
	}
	if err := syncDirectory(dir); err != nil {
		return err
	}
	remove = false
	return nil
}

func syncDirectory(path string) error {
	dir, err := os.Open(path)
	if err != nil {
		return err
	}
	defer dir.Close()
	return dir.Sync()
}

func (d *Daemon) gitTrackedSource(source string) (bool, string, error) {
	resolvedSource, err := localMachine().resolveSymlinks(source)
	if err != nil {
		return false, source, fmt.Errorf("resolve source for Git tracking check: %w", err)
	}
	dir := filepath.Dir(resolvedSource)
	var tracked bool
	var display string
	err = d.gitExecution().Run(context.Background(), gitTask{Kind: gitTaskSeedFile, Lane: gitInteractive}, func(ctx context.Context, client *attngit.Client) error {
		rootRaw, rootErr := client.Output(ctx, attngit.OpMetadata, dir, "rev-parse", "--show-toplevel")
		if rootErr != nil {
			var exit *exec.ExitError
			if errors.As(rootErr, &exit) {
				display = source
				return nil
			}
			return fmt.Errorf("check source repository: %w", rootErr)
		}
		root := strings.TrimSpace(string(rootRaw))
		rel, relErr := filepath.Rel(root, resolvedSource)
		if relErr != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
			display = source
			return nil
		}
		relative := filepath.ToSlash(rel)
		output, trackErr := client.Combined(ctx, attngit.OpMetadata, root, "ls-files", "--error-unmatch", "--", ":(literal)"+relative)
		if trackErr == nil {
			tracked, display = true, relative
			return nil
		}
		var exit *exec.ExitError
		if errors.As(trackErr, &exit) && exit.ExitCode() == 1 {
			display = relative
			return nil
		}
		return fmt.Errorf("check whether %s is tracked by Git: %w: %s", relative, trackErr, strings.TrimSpace(string(output)))
	})
	return tracked, display, err
}

func (d *Daemon) detachLegacyLinkedDocument(seedID string, authorSession protocol.SessionID, by who.Actor, legacy garden.LinkedDocument) error {
	for _, current := range d.seedFileReferences(seedID) {
		candidate := linkedDocumentFromProtocol(&current)
		if candidate != nil && candidate.Identity() == legacy.Identity() {
			_, err := d.appendSeedNote(seedID, "", by, garden.NoteKindDetach, &legacy, false, authorSession)
			return err
		}
	}
	return nil
}

func (d *Daemon) handleSeedFileTarget(client *wsClient, msg *protocol.SeedFileTargetMessage) {
	result := protocol.SeedFileTargetResultMessage{
		Event: protocol.EventSeedFileTargetResult, RequestID: msg.RequestID,
	}
	fail := func(err error) {
		result.Error = protocol.Ptr(err.Error())
		d.sendToClient(client, result)
	}
	filename, err := seedFileTargetFilename(msg.RelativeTarget)
	if err != nil {
		fail(err)
		return
	}
	target := &protocol.SeedFileTargetResult{RelativeTarget: msg.RelativeTarget}
	switch purpose := strings.TrimSpace(msg.Purpose); purpose {
	case "file", "link":
		if _, ok := seedFileLinkExtensions[strings.ToLower(filepath.Ext(filename))]; purpose == "link" && !ok {
			fail(fmt.Errorf("%q is not a safe Markdown document or image target", filename))
			return
		}
		path, err := d.seedFilePathOn(protocol.Deref(msg.Host), msg.SeedID, filename)
		if err != nil {
			fail(err)
			return
		}
		target.Path = protocol.Ptr(path)
	case "image":
		mimeType, ok := seedFileImageTypes[strings.ToLower(filepath.Ext(filename))]
		if !ok {
			fail(fmt.Errorf("%q is not a supported image", filename))
			return
		}
		_, dir, err := d.seedFileDir(msg.SeedID, false)
		if err != nil {
			fail(err)
			return
		}
		path, info, err := managedSeedFile(dir, filename)
		if err != nil {
			fail(err)
			return
		}
		file, openedInfo, openErr := openRegularNoFollow(path)
		if openErr != nil {
			fail(openErr)
			return
		}
		if !os.SameFile(info, openedInfo) {
			_ = file.Close()
			fail(fmt.Errorf("%q changed before it could be read", filename))
			return
		}
		content, readErr := io.ReadAll(io.LimitReader(file, maxAssetBytes+1))
		closeErr := file.Close()
		if err := errors.Join(readErr, closeErr); err != nil {
			fail(err)
			return
		}
		if len(content) > maxAssetBytes {
			fail(fmt.Errorf("image exceeds the %d byte read cap", maxAssetBytes))
			return
		}
		target.MimeType = protocol.Ptr(mimeType)
		target.DataBase64 = protocol.Ptr(base64.StdEncoding.EncodeToString(content))
	default:
		fail(fmt.Errorf("seed file target purpose %q is not image, link, or file", msg.Purpose))
		return
	}
	result.Success = true
	result.Result = target
	d.sendToClient(client, result)
}

// seedFilePathOn is where the seed's file is on the machine host: the home's own file, or
// the file in that outpost's copy of the seed's Notebook folder.
func (d *Daemon) seedFilePathOn(host, seedID, filename string) (string, error) {
	if host == "" || host == d.store.MachineID() {
		_, dir, err := d.seedFileDir(seedID, false)
		if err != nil {
			return "", err
		}
		path, _, err := managedSeedFile(dir, filename)
		return path, err
	}
	folder, _, err := d.seedNotebookFolder(seedID)
	if err != nil {
		return "", err
	}
	return Call[string](d.life.Context(), d.router(), protocol.SeedFilePathHereMessage{
		Cmd: protocol.CmdSeedFilePathHere, Host: host, SeedID: seedID, NotebookFolder: folder, Filename: filename,
	})
}

func (d *Daemon) seedFilePathHere(_ context.Context, msg protocol.SeedFilePathHereMessage) (string, error) {
	root, err := d.outpostNotebookCopy(msg.NotebookFolder)
	if err != nil {
		return "", err
	}
	_, dir, err := d.seedFileDirIn(root, msg.SeedID, false)
	if err != nil {
		return "", err
	}
	path, _, err := managedSeedFile(dir, msg.Filename)
	return path, err
}

func managedSeedFile(dir, filename string) (string, os.FileInfo, error) {
	path := filepath.Join(dir, filename)
	info, err := os.Lstat(path)
	if err != nil {
		return "", nil, err
	}
	if info.Mode()&os.ModeSymlink != 0 || !info.Mode().IsRegular() {
		return "", nil, fmt.Errorf("%q is not a regular seed file", filename)
	}
	return path, info, nil
}

func (d *Daemon) handleSeedFileTransfer(ctx context.Context, conn net.Conn, msg *protocol.SeedFileTransferMessage, by who.Actor) {
	ctx, cancel := d.connectionContext(ctx, conn)
	defer cancel()
	result, err := d.submitSeedFileTransfer(ctx, msg, by)
	if err != nil {
		d.sendGardenError(conn, "file", err)
		return
	}
	d.sendGardenResponse(conn, protocol.Response{Ok: true, SeedFileTransferResult: result})
}
