package daemon

import (
	"encoding/base64"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) phoneArtifact(conn *homeGatewayConn, id string) (store.Artifact, error) {
	if !d.on(setting.ArtifactsEnabled) {
		return store.Artifact{}, setting.ArtifactsEnabled.Refusal()
	}
	artifact, err := d.profileStore(conn.phone.ProfileID).Artifact(id)
	if errors.Is(err, store.ErrArtifactNotFound) || profiles.CodeOf(err) == profiles.CodeCrossProfile || err == nil && artifact.ProfileID != conn.phone.ProfileID {
		return store.Artifact{}, fmt.Errorf("no artifact %s", id)
	}
	return artifact, err
}

func (d *Daemon) homeGatewayArtifactGet(conn *homeGatewayConn, command homegateway.HomeGatewayArtifactGet) error {
	chunk, err := d.phoneArtifactChunk(conn, command)
	if err != nil {
		return homeGatewaySend(conn, homegateway.HomeGatewayArtifactError{Event: "artifact_error", RequestID: command.RequestID, ArtifactID: command.ArtifactID, Message: err.Error()})
	}
	return homeGatewaySend(conn, chunk)
}

func (d *Daemon) phoneArtifactChunk(conn *homeGatewayConn, command homegateway.HomeGatewayArtifactGet) (homegateway.HomeGatewayArtifactChunk, error) {
	artifact, err := d.phoneArtifact(conn, strings.TrimSpace(command.ArtifactID))
	if err != nil {
		return homegateway.HomeGatewayArtifactChunk{}, err
	}
	if !artifact.WithdrawnAt.IsZero() {
		return homegateway.HomeGatewayArtifactChunk{}, fmt.Errorf("artifact %s was withdrawn", artifact.Name)
	}
	version := artifact.Latest()
	if command.Version != nil {
		var ok bool
		if version, ok = artifact.Version(*command.Version); !ok {
			return homegateway.HomeGatewayArtifactChunk{}, fmt.Errorf("artifact %s has versions 1 to %d", artifact.Name, len(artifact.Versions))
		}
	}
	if command.Offset < 0 || command.Offset > version.Bytes {
		return homegateway.HomeGatewayArtifactChunk{}, fmt.Errorf("offset %d is outside version %d of artifact %s, which holds %d bytes", command.Offset, version.Version, artifact.Name, version.Bytes)
	}
	data, err := readArtifactChunk(artifactFile(artifact.ID, version.SHA256), command.Offset, min(homeGatewayImageChunkBytes, version.Bytes-command.Offset))
	if errors.Is(err, fs.ErrNotExist) {
		return homegateway.HomeGatewayArtifactChunk{}, fmt.Errorf("artifact %s was withdrawn", artifact.Name)
	}
	if err != nil {
		d.logf("Home Gateway: reading version %d of artifact %s for phone %s: %v", version.Version, artifact.ID, conn.phone.PhoneID, err)
		return homegateway.HomeGatewayArtifactChunk{}, fmt.Errorf("this home could not read version %d of artifact %s", version.Version, artifact.Name)
	}
	return homegateway.HomeGatewayArtifactChunk{
		Event:      "artifact_chunk",
		RequestID:  command.RequestID,
		ArtifactID: artifact.ID,
		Version:    version.Version,
		Offset:     command.Offset,
		Size:       version.Bytes,
		Sha256:     version.SHA256,
		Width:      optionalInt(version.Width),
		Policy:     artifactPolicy,
		DataBase64: base64.StdEncoding.EncodeToString(data),
	}, nil
}

func readArtifactChunk(path string, offset, length int) ([]byte, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	data := make([]byte, length)
	if _, err := io.ReadFull(io.NewSectionReader(file, int64(offset), int64(length)), data); err != nil {
		return nil, err
	}
	return data, nil
}

func (d *Daemon) phoneArtifactChanged(conn *homeGatewayConn, id string) (homegateway.HomeGatewayArtifactChanged, bool) {
	artifact, err := d.phoneArtifact(conn, id)
	if err != nil {
		return homegateway.HomeGatewayArtifactChanged{}, false
	}
	_, receiver := d.artifactReceiver(artifact)
	changed := homegateway.HomeGatewayArtifactChanged{Event: "artifact_changed", ArtifactID: artifact.ID, Version: artifact.Latest().Version, Receiver: protocol.Ptr(receiver)}
	if !artifact.WithdrawnAt.IsZero() {
		changed.Withdrawn = protocol.Ptr(true)
	}
	return changed, true
}

func (d *Daemon) homeGatewayArtifactOpen(conn *homeGatewayConn, command homegateway.HomeGatewayArtifactOpen) error {
	id := strings.TrimSpace(command.ArtifactID)
	conn.holdArtifact(id)
	changed, ok := d.phoneArtifactChanged(conn, id)
	if !ok {
		conn.releaseArtifact(id)
		return nil
	}
	return homeGatewaySend(conn, changed)
}

func (d *Daemon) homeGatewayArtifactClose(conn *homeGatewayConn, command homegateway.HomeGatewayArtifactClose) error {
	conn.releaseArtifact(strings.TrimSpace(command.ArtifactID))
	return nil
}

func (d *Daemon) homeGatewaySendArtifactChanges(conn *homeGatewayConn) error {
	for _, id := range conn.takeArtifactChanges() {
		if changed, ok := d.phoneArtifactChanged(conn, id); ok {
			if err := homeGatewaySend(conn, changed); err != nil {
				return err
			}
		}
	}
	return nil
}

func (c *homeGatewayConn) holdArtifact(id string) {
	c.artifactsMu.Lock()
	defer c.artifactsMu.Unlock()
	c.openArtifacts[id] = struct{}{}
}

func (c *homeGatewayConn) releaseArtifact(id string) {
	c.artifactsMu.Lock()
	defer c.artifactsMu.Unlock()
	delete(c.openArtifacts, id)
	delete(c.changedArtifacts, id)
}

func (c *homeGatewayConn) artifactChanged(id string) bool {
	c.artifactsMu.Lock()
	defer c.artifactsMu.Unlock()
	if _, open := c.openArtifacts[id]; !open {
		return false
	}
	c.changedArtifacts[id] = struct{}{}
	return true
}

func (c *homeGatewayConn) takeArtifactChanges() []string {
	c.artifactsMu.Lock()
	defer c.artifactsMu.Unlock()
	ids := []string{}
	for id := range c.changedArtifacts {
		if _, open := c.openArtifacts[id]; open {
			ids = append(ids, id)
		}
	}
	clear(c.changedArtifacts)
	slices.Sort(ids)
	return ids
}

func (g *homeGatewayConns) artifactChanged(id string) {
	g.mu.Lock()
	defer g.mu.Unlock()
	for conn := range g.conns {
		if !conn.artifactChanged(id) {
			continue
		}
		select {
		case conn.artifactsChanged <- struct{}{}:
		default:
		}
	}
}

func artifactGetUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayArtifactError{Event: "artifact_error", RequestID: to.RequestID, ArtifactID: to.ArtifactID, Message: why}
}
