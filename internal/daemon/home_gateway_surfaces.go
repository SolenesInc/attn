package daemon

import (
	"errors"
	"slices"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/surface"
)

const surfaceChangedEvent = "surface_changed"

// A board of 400 cards is 379 KB in 3,605 nodes, and a table of 1,000 rows is 97 KB. The phone draws the first 25 of
// each list, in 0.9 s and 0.6 s on an iPhone 17 Pro Simulator and 1.7 s and 0.5 s on an Android emulator (s-4y6yrg).
const maxPhoneSurfaceBytes = 4 << 20

func (d *Daemon) phoneSurfaceFrame(conn *homeGatewayConn, id string) ([]byte, error) {
	changed := homegateway.HomeGatewaySurfaceChanged{Event: surfaceChangedEvent, Surface: id}
	if !d.on(setting.SurfacesEnabled) {
		changed.Off = protocol.Ptr(true)
		return homeGatewayMarshal(changed)
	}
	s, err := d.lookupSessionSurface(conn.phone.ProfileID, id)
	if err != nil {
		conn.surfaces.release(id)
		changed.Closed = protocol.Ptr(true)
		return homeGatewayMarshal(changed)
	}
	d.home.surfaces.mu.Lock()
	changed.Title = optionalText(s.title)
	changed.Nodes = s.tree.Snapshot()
	d.home.surfaces.mu.Unlock()
	frame, err := homeGatewayMarshal(changed)
	if err != nil || len(frame) <= maxPhoneSurfaceBytes {
		return frame, err
	}
	return homeGatewayMarshal(homegateway.HomeGatewaySurfaceChanged{Event: surfaceChangedEvent, Surface: id, TooLargeBytes: protocol.Ptr(len(frame))})
}

func (d *Daemon) homeGatewaySurfaceOpen(conn *homeGatewayConn, command homegateway.HomeGatewaySurfaceOpen) error {
	conn.surfaces.hold(command.Surface)
	conn.surfaces.noteChanged(command.Surface)
	return nil
}

func (d *Daemon) homeGatewaySurfaceClose(conn *homeGatewayConn, command homegateway.HomeGatewaySurfaceClose) error {
	conn.surfaces.release(command.Surface)
	return nil
}

func (d *Daemon) homeGatewaySendSurfaceChanges(conn *homeGatewayConn) error {
	for _, id := range conn.surfaces.takeChanged() {
		frame, err := d.phoneSurfaceFrame(conn, id)
		if err != nil {
			return err
		}
		if err := conn.sendRaw(frame); err != nil {
			return err
		}
	}
	return nil
}

func (d *Daemon) homeGatewaySurfaceActionLater(conn *homeGatewayConn, command homegateway.HomeGatewaySurfaceAction) error {
	d.life.Go("homeGatewaySurfaceAction", func() {
		result := homegateway.HomeGatewaySurfaceActionResult{Event: "surface_action_result", RequestID: command.RequestID}
		ran, err := d.runSurfaceAction(surfaceAction{
			profileID: conn.phone.ProfileID, surface: command.Surface, nodeID: command.NodeID,
			action: command.Action, runID: command.RunID, args: command.Args,
		})
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			result.Outcome = protocol.Ptr(homegateway.HomeGatewayActionOutcome(ran.outcome))
			result.Reason = optionalText(ran.reason)
		}
		select {
		case conn.surfaceResults <- result:
		case <-conn.ctx.Done():
		}
	})
	return nil
}

func (d *Daemon) homeGatewaySendSurfaceChangesThenResult(conn *homeGatewayConn, result homegateway.HomeGatewaySurfaceActionResult) error {
	if err := d.homeGatewaySendSurfaceChanges(conn); err != nil {
		return err
	}
	return homeGatewaySend(conn, result)
}

func surfaceActionUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewaySurfaceActionResult{Event: "surface_action_result", RequestID: to.RequestID, Error: &why}
}

func (d *Daemon) surfaceShowsFile(profileID, id, target string) (linkedFile, error) {
	if !d.on(setting.SurfacesEnabled) {
		return linkedFile{}, setting.SurfacesEnabled.Refusal()
	}
	s, err := d.lookupSessionSurface(profileID, id)
	if err != nil {
		return linkedFile{}, err
	}
	d.home.surfaces.mu.Lock()
	defer d.home.surfaces.mu.Unlock()
	return fileOf(s.tree, s.host, target)
}

func fileOf(shown *surface.Surface, host, target string) (linkedFile, error) {
	if target == "" || !slices.Contains(shown.Files(), target) {
		return linkedFile{}, errors.New("this surface shows no such file")
	}
	return linkedFile{host: host, path: target}, nil
}

func (d *Daemon) moduleShowsFile(profileID, module, data, target string) (linkedFile, error) {
	if !d.on(setting.ModulesEnabled) {
		return linkedFile{}, setting.ModulesEnabled.Refusal()
	}
	source, err := d.home.modules.Running(profileID, module)
	if err != nil {
		return linkedFile{}, err
	}
	d.home.moduleData.mu.Lock()
	defer d.home.moduleData.mu.Unlock()
	tree, err := d.moduleTreeLocked(profileID, source.Manifest)
	if err != nil {
		return linkedFile{}, err
	}
	kept, _ := tree[data].(map[string]any)
	return fileOf(surface.Load(kept["nodes"]), "", target)
}
