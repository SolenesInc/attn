package daemon

import (
	"encoding/json"
	"fmt"
	"net"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

const modelCostsMostDays = int(modelCallLogRetention / (24 * time.Hour))

func (d *Daemon) modelCosts(profile string, days int) (*protocol.ModelCosts, error) {
	if days < 1 || days > modelCostsMostDays {
		return nil, fmt.Errorf("days must be 1 to %d, the days attn keeps model calls, not %d", modelCostsMostDays, days)
	}
	since := d.clock.Now().Add(-time.Duration(days) * 24 * time.Hour)
	tasks, err := d.store.TaskCosts(profile, since)
	if err != nil {
		return nil, err
	}
	costs := &protocol.ModelCosts{Days: days, Tasks: tasks}
	if d.on(setting.AttentionSupervisor) {
		runs, err := d.store.NoticeRunCost(profile, since)
		if err != nil {
			return nil, err
		}
		costs.NoticeRuns = &runs
	}
	return costs, nil
}

func (d *Daemon) handleModelCosts(conn net.Conn, msg *protocol.ModelCostsMessage, caller protocol.SessionID) {
	profile, err := d.resolveGardenProfile(caller, protocol.Deref(msg.ProfileID), "")
	var costs *protocol.ModelCosts
	if err == nil {
		costs, err = d.modelCosts(profile.ID, msg.Days)
	}
	if err != nil {
		d.sendError(conn, err.Error())
		return
	}
	_ = json.NewEncoder(conn).Encode(protocol.Response{Ok: true, ModelCosts: costs})
}

func (d *Daemon) handleModelCostsWS(client *wsClient, msg *protocol.ModelCostsMessage) {
	costs, err := d.modelCosts(d.profileForClient(client), msg.Days)
	event := &protocol.WebSocketEvent{Event: protocol.EventModelCostsResult, RequestID: msg.RequestID, Success: protocol.Ptr(err == nil), ModelCosts: costs}
	if err != nil {
		event.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, event)
}
