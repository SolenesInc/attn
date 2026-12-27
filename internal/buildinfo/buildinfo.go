package buildinfo

import (
	"bytes"
	"encoding/binary"
	"errors"
	"fmt"
	"runtime/debug"
	"strings"
)

var (
	Version           = "dev"
	Channel           = "unknown"
	BuildTime         = "unknown"
	SourceFingerprint = "unknown"
	GitCommit         = "unknown"
	SnapshotFormat    = "unknown"
	ReleaseSource     = "https://github.com/SolenesInc/attn/releases/download"
	RepositoryPath    = ""
	Dirty             bool
)

type Override struct {
	Version           string
	Channel           string
	BuildTime         string
	SourceFingerprint string
	GitCommit         string
	SnapshotFormat    string
	ReleaseSource     string
	RepositoryPath    string
}

func DefaultOverride() Override {
	return Override{
		Version:           "dev",
		Channel:           "unknown",
		BuildTime:         "unknown",
		SourceFingerprint: "unknown",
		GitCommit:         "unknown",
		SnapshotFormat:    "unknown",
		ReleaseSource:     "https://github.com/SolenesInc/attn/releases/download",
		RepositoryPath:    "",
	}
}

const (
	overrideSlotSize = 4096
	overrideMagicLen = 32
	overrideHeader   = overrideMagicLen + 4
	overrideMask     = 0x5A
)

var overrideSlot = [overrideSlotSize]byte{
	0x61, 0x74, 0x74, 0x6e, 0x2d, 0x62, 0x75, 0x69,
	0x6c, 0x64, 0x69, 0x6e, 0x66, 0x6f, 0x2d, 0x73,
	0x6c, 0x6f, 0x74, 0x2d, 0x76, 0x31, 0x3a, 0x9f,
	0x2c, 0xd4, 0x71, 0x08, 0xe3, 0x55, 0xb6, 0x1a,
}

func overrideMagic() []byte {
	masked := [overrideMagicLen]byte{
		0x61 ^ overrideMask, 0x74 ^ overrideMask, 0x74 ^ overrideMask, 0x6e ^ overrideMask,
		0x2d ^ overrideMask, 0x62 ^ overrideMask, 0x75 ^ overrideMask, 0x69 ^ overrideMask,
		0x6c ^ overrideMask, 0x64 ^ overrideMask, 0x69 ^ overrideMask, 0x6e ^ overrideMask,
		0x66 ^ overrideMask, 0x6f ^ overrideMask, 0x2d ^ overrideMask, 0x73 ^ overrideMask,
		0x6c ^ overrideMask, 0x6f ^ overrideMask, 0x74 ^ overrideMask, 0x2d ^ overrideMask,
		0x76 ^ overrideMask, 0x31 ^ overrideMask, 0x3a ^ overrideMask, 0x9f ^ overrideMask,
		0x2c ^ overrideMask, 0xd4 ^ overrideMask, 0x71 ^ overrideMask, 0x08 ^ overrideMask,
		0xe3 ^ overrideMask, 0x55 ^ overrideMask, 0xb6 ^ overrideMask, 0x1a ^ overrideMask,
	}
	out := make([]byte, overrideMagicLen)
	for i, b := range masked {
		out[i] = b ^ overrideMask
	}
	return out
}

// AppOverride is what an app is, in the order that native/crates/attn-app/src/build.rs reads.
type AppOverride struct {
	Version           string
	BuildTime         string
	SourceFingerprint string
	GitCommit         string
	Instance          string
	WSPort            string
	BundleID          string
}

func encode(fields []string) ([]byte, error) {
	var buf []byte
	for _, f := range fields {
		buf = binary.LittleEndian.AppendUint32(buf, uint32(len(f)))
		buf = append(buf, f...)
	}
	if len(buf) > overrideSlotSize-overrideHeader {
		return nil, fmt.Errorf("buildinfo override (%d bytes) exceeds slot capacity (%d)", len(buf), overrideSlotSize-overrideHeader)
	}
	return buf, nil
}

func applyOverrideSlot() {
	n := binary.LittleEndian.Uint32(overrideSlot[overrideMagicLen:overrideHeader])
	if n == 0 || int(n) > overrideSlotSize-overrideHeader {
		return
	}
	data := overrideSlot[overrideHeader : overrideHeader+int(n)]
	targets := [8]*string{
		&Version, &Channel, &BuildTime, &SourceFingerprint,
		&GitCommit, &SnapshotFormat, &ReleaseSource, &RepositoryPath,
	}
	var values [8]string
	for i := range targets {
		if len(data) < 4 {
			return
		}
		l := int(binary.LittleEndian.Uint32(data[:4]))
		data = data[4:]
		if l < 0 || l > len(data) {
			return
		}
		values[i] = string(data[:l])
		data = data[l:]
	}
	if len(data) != 0 {
		return
	}
	for i, dst := range targets {
		*dst = values[i]
	}
}

func Patch(executable []byte, o Override) ([]byte, error) {
	return patch(executable, []string{
		o.Version, o.Channel, o.BuildTime, o.SourceFingerprint,
		o.GitCommit, o.SnapshotFormat, o.ReleaseSource, o.RepositoryPath,
	})
}

func PatchApp(executable []byte, o AppOverride) ([]byte, error) {
	return patch(executable, []string{
		o.Version, o.BuildTime, o.SourceFingerprint, o.GitCommit, o.Instance, o.WSPort, o.BundleID,
	})
}

func patch(executable []byte, fields []string) ([]byte, error) {
	payload, err := encode(fields)
	if err != nil {
		return nil, err
	}
	magic := overrideMagic()
	idx := bytes.Index(executable, magic)
	if idx < 0 {
		return nil, errors.New("buildinfo override slot not found in executable")
	}
	if bytes.Contains(executable[idx+1:], magic) {
		return nil, errors.New("multiple buildinfo override slots found in executable")
	}
	if idx+overrideSlotSize > len(executable) {
		return nil, errors.New("truncated buildinfo override slot in executable")
	}
	patched := bytes.Clone(executable)
	clear(patched[idx+overrideMagicLen : idx+overrideSlotSize])
	binary.LittleEndian.PutUint32(patched[idx+overrideMagicLen:idx+overrideHeader], uint32(len(payload)))
	copy(patched[idx+overrideHeader:], payload)
	return patched, nil
}

func init() {
	applyOverrideSlot()
	info, ok := debug.ReadBuildInfo()
	if !ok {
		return
	}
	vcsModified := false
	for _, setting := range info.Settings {
		switch setting.Key {
		case "vcs.revision":
			if GitCommit == "unknown" {
				GitCommit = setting.Value
			}
		case "vcs.modified":
			vcsModified = setting.Value == "true"
		}
	}
	Dirty = shippedSourceDiffersFromCommit(SourceFingerprint, vcsModified)
}

func shippedSourceDiffersFromCommit(fingerprint string, vcsModified bool) bool {
	switch {
	case strings.HasPrefix(fingerprint, "tree:"):
		return true
	case strings.HasPrefix(fingerprint, "git:"):
		return false
	default:
		return vcsModified
	}
}
