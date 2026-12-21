package daemon

import (
	"encoding/json"
	"errors"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type launchDesktopWrite struct {
	ref     *string
	name    *string
	setting *protocol.LaunchDesktopSetting
}

func protocolLaunchItem(item store.LaunchDesktopItem) protocol.LaunchDesktopItem {
	setting := protocol.LaunchDesktopSetting{Label: protocol.Ptr(item.Label)}
	if item.DesktopID != "" {
		setting.DesktopID = protocol.Ptr(item.DesktopID)
	}
	return protocol.LaunchDesktopItem{Kind: protocol.LaunchDesktopKind(item.Kind), ItemID: item.ID, Name: item.Name, ProfileID: item.ProfileID, Setting: setting, Confirmed: item.Confirmed}
}

func (d *Daemon) launchDesktopResult(scope, action, requestID, kind, id string, setting *protocol.LaunchDesktopSetting, ref, name *string) protocol.LaunchDesktopResultMessage {
	write := setting != nil || ref != nil
	result := protocol.LaunchDesktopResultMessage{Event: protocol.EventLaunchDesktopResult, Action: action, RequestID: requestID}
	if kind == "automation" && write {
		d.automationMu.Lock()
		defer d.automationMu.Unlock()
		if member, checkErr := d.automationTargetsMember(id); checkErr != nil {
			result.Error = protocol.Ptr(checkErr.Error())
			return result
		} else if member {
			result.Error = protocol.Ptr("an automation that messages a member opens no desktop")
			return result
		}
	}
	if id == "" && !write {
		var profileList []profiles.Profile
		if scope != "" {
			profile, readErr := d.store.LiveProfile(scope)
			if readErr != nil {
				result.Error = protocol.Ptr(readErr.Error())
				return result
			}
			profileList = []profiles.Profile{profile}
		} else {
			var readErr error
			profileList, readErr = d.store.ListProfiles(false)
			if readErr != nil {
				result.Error = protocol.Ptr(readErr.Error())
				return result
			}
		}
		for _, profile := range profileList {
			ps := d.profileStore(profile.ID)
			items, readErr := ps.LaunchDesktopItems()
			if readErr != nil {
				result.Error = protocol.Ptr(readErr.Error())
				return result
			}
			for _, item := range items {
				result.Items = append(result.Items, protocolLaunchItem(item))
			}
			_, desktops, readErr := ps.Arrangement()
			if readErr != nil {
				result.Error = protocol.Ptr(readErr.Error())
				return result
			}
			for _, desktop := range desktops {
				wire, encodeErr := d.protocolDesktop(desktop)
				if encodeErr != nil {
					result.Error = protocol.Ptr(encodeErr.Error())
					return result
				}
				result.Desktops = append(result.Desktops, wire)
			}
		}
		result.Success = true
		return result
	}
	if scope != "" {
		if _, readErr := d.profileStore(scope).LaunchDesktopItem(kind, id); profiles.CodeOf(readErr) == profiles.CodeCrossProfile {
			result.Error = protocol.Ptr(readErr.Error())
			return result
		}
	}
	chosen := storeLaunchSetting(setting)
	var err error
	if ref != nil {
		var item store.LaunchDesktopItem
		if scope != "" {
			item, err = d.profileStore(scope).LaunchDesktopItem(kind, id)
		} else {
			item, err = d.store.LaunchDesktopItem(kind, id)
		}
		if err == nil {
			var fromRef store.LaunchDesktopSetting
			fromRef, err = d.launchDesktopFromRef(item.ProfileID, item.Name, *ref, name)
			chosen = &fromRef
		}
	}
	var launchFact store.BusEvent
	if err == nil && chosen != nil {
		if kind == "crew" {
			launchFact = busFact(FactCrewUpdated, id)
		} else {
			launchFact = busFact(FactAutomationChanged, id)
		}
		if scope != "" {
			err = d.profileStore(scope).SetLaunchDesktop(kind, id, *chosen, launchFact)
		} else {
			err = d.store.SetLaunchDesktop(kind, id, *chosen, launchFact)
		}
	}
	if err == nil {
		var item store.LaunchDesktopItem
		var desktops []profiles.Desktop
		var readErr error
		if scope != "" {
			item, desktops, readErr = d.profileStore(scope).LaunchDesktopChoices(kind, id)
		} else {
			item, desktops, readErr = d.store.LaunchDesktopChoices(kind, id)
		}
		err = readErr
		if err == nil {
			items, readErr := d.profileStore(item.ProfileID).LaunchDesktopItems()
			if readErr != nil {
				result.Error = protocol.Ptr(readErr.Error())
				return result
			}
			for _, candidate := range items {
				result.Items = append(result.Items, protocolLaunchItem(candidate))
			}
			wire := protocolLaunchItem(item)
			result.Item = &wire
			result.Desktops = []protocol.Desktop{}
			for _, desktop := range desktops {
				wire, encodeErr := d.protocolDesktop(desktop)
				if encodeErr != nil {
					err = encodeErr
					break
				}
				result.Desktops = append(result.Desktops, wire)
			}
		}
	}
	result.Success = err == nil
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	if err == nil && chosen != nil {
		d.publishArrangementChanged(result.Item.ProfileID)
		d.announceCommitted()
	}
	return result
}

func (d *Daemon) automationTargetsMember(id string) (bool, error) {
	definitionID, err := strconv.Atoi(strings.TrimSpace(id))
	if err != nil {
		return false, nil
	}
	def, err := d.store.GetAutomationDefinition(definitionID)
	if err != nil || def == nil {
		return false, err
	}
	var spec automation.DefinitionSpec
	if err := json.Unmarshal([]byte(def.SpecJSON), &spec); err != nil {
		return false, nil
	}
	return spec.Member != "", nil
}

func (d *Daemon) handleLaunchDesktopGet(client *wsClient, msg *protocol.LaunchDesktopGetMessage) {
	d.sendToClient(client, d.launchDesktopResult(client.selectedProfile(), msg.Cmd, msg.RequestID, string(msg.Kind), msg.ItemID, nil, nil, nil))
}
func (d *Daemon) handleLaunchDesktopSet(client *wsClient, msg *protocol.LaunchDesktopSetMessage) {
	d.sendToClient(client, d.launchDesktopResult(client.selectedProfile(), msg.Cmd, msg.RequestID, string(msg.Kind), msg.ItemID, msg.Setting, msg.DesktopRef, msg.DesktopName))
}

func storeLaunchSetting(setting *protocol.LaunchDesktopSetting) *store.LaunchDesktopSetting {
	if setting == nil || (protocol.Deref(setting.DesktopID) == "" && protocol.Deref(setting.DesktopName) == "") {
		return nil
	}
	return &store.LaunchDesktopSetting{DesktopID: protocol.Deref(setting.DesktopID), DesktopName: protocol.Deref(setting.DesktopName)}
}

func (d *Daemon) launchDesktopFromRef(profileID, itemName, ref string, name *string) (store.LaunchDesktopSetting, error) {
	newName := itemName
	if name != nil {
		newName = *name
	}
	if ref == "own" {
		if name == nil || strings.TrimSpace(*name) == "" {
			return store.LaunchDesktopSetting{Own: true}, nil
		}
		return store.LaunchDesktopSetting{DesktopName: *name}, nil
	}
	profile, err := d.liveLaunchProfile(profileID)
	if err != nil {
		return store.LaunchDesktopSetting{}, err
	}
	desktop, err := d.resolveDesktopRef(profile, ref)
	if err == nil && name != nil {
		return store.LaunchDesktopSetting{}, errors.New("a desktop name needs a launch desktop of own or an empty slot")
	}
	if err == nil {
		return store.LaunchDesktopSetting{DesktopID: desktop.ID}, nil
	}
	if numbered := profiles.NumberedDesktopRef(profileID, ref); numbered != "" && profiles.IsNotFound(err) {
		return store.LaunchDesktopSetting{DesktopID: numbered, DesktopName: newName}, nil
	}
	return store.LaunchDesktopSetting{}, err
}
