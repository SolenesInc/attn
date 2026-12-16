package daemon

import (
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

type phonePushRole string

const (
	phonePushRoleCrew         phonePushRole = "crew"
	phonePushRoleOrchestrator phonePushRole = "orchestrator"
	phonePushRoleBuilder      phonePushRole = "builder"
	phonePushRolePathfinder   phonePushRole = "pathfinder"
	phonePushRolePrototyper   phonePushRole = "prototyper"
	phonePushRoleOther        phonePushRole = "other"
)

var phonePushRoles = []phonePushRole{
	phonePushRoleCrew,
	phonePushRoleOrchestrator,
	phonePushRoleBuilder,
	phonePushRolePathfinder,
	phonePushRolePrototyper,
	phonePushRoleOther,
}

const (
	phonePushRolesAll  = "all"
	phonePushRolesNone = "none"
)

type phonePushRules struct {
	everyRole  bool
	roles      map[phonePushRole]bool
	asksAlways bool
}

func parsePhonePushRoles(value string) (phonePushRules, error) {
	value = strings.ToLower(strings.TrimSpace(value))
	switch value {
	case "", phonePushRolesAll:
		return phonePushRules{everyRole: true}, nil
	case phonePushRolesNone:
		return phonePushRules{roles: map[phonePushRole]bool{}}, nil
	}
	rules := phonePushRules{roles: map[phonePushRole]bool{}}
	for _, part := range strings.Split(value, ",") {
		role := phonePushRole(strings.TrimSpace(part))
		if !knownPhonePushRole(role) {
			return phonePushRules{}, fmt.Errorf("%s is all, none, or a comma list of %s; %q is not one of them", setting.PhonePushRoles.Key, phonePushRoleList(), part)
		}
		rules.roles[role] = true
	}
	return rules, nil
}

func parsePhonePushAsksAlways(value string) (bool, error) {
	switch strings.ToLower(strings.TrimSpace(value)) {
	case "", "on":
		return true, nil
	case "off":
		return false, nil
	}
	return false, fmt.Errorf("%s is on or off, not %q", setting.PhonePushAsksAlways.Key, value)
}

func knownPhonePushRole(role phonePushRole) bool {
	for _, known := range phonePushRoles {
		if role == known {
			return true
		}
	}
	return false
}

func phonePushRoleList() string {
	names := make([]string, len(phonePushRoles))
	for i, role := range phonePushRoles {
		names[i] = string(role)
	}
	return strings.Join(names, ", ")
}

func (r phonePushRules) rolesValue() string {
	if r.everyRole {
		return phonePushRolesAll
	}
	var names []string
	for _, role := range phonePushRoles {
		if r.roles[role] {
			names = append(names, string(role))
		}
	}
	if len(names) == 0 {
		return phonePushRolesNone
	}
	return strings.Join(names, ",")
}

func (r phonePushRules) allows(role phonePushRole, kind string) bool {
	if r.everyRole || r.roles[role] {
		return true
	}
	return kind == phonePushAsk && r.asksAlways
}

func (d *Daemon) phonePushRules(profileID string) phonePushRules {
	rules, err := parsePhonePushRoles(d.store.ProfileSetting(profileID, setting.PhonePushRoles.Key))
	if err != nil {
		d.logf("phone push: %v; notifying every role", err)
		rules = phonePushRules{everyRole: true}
	}
	rules.asksAlways, err = parsePhonePushAsksAlways(d.store.ProfileSetting(profileID, setting.PhonePushAsksAlways.Key))
	if err != nil {
		d.logf("phone push: %v; asks always notify", err)
		rules.asksAlways = true
	}
	return rules
}

func (d *Daemon) phonePushRulesAllow(note phonePushNote) bool {
	rules := d.phonePushRules(note.ProfileID)
	return rules.everyRole || rules.allows(d.phonePushRoleOf(protocol.SessionID(note.SessionID)), note.Kind)
}

func (d *Daemon) phonePushRoleOf(sessionID protocol.SessionID) phonePushRole {
	if sessionID == "" {
		return phonePushRoleOther
	}
	if _, crew := d.crewMemberForSession(sessionID); crew || d.isChiefOfStaffSession(sessionID) {
		return phonePushRoleCrew
	}
	role := d.sessionDelegationRoles()[sessionID]
	if role == nil || role.Builtin == nil {
		return phonePushRoleOther
	}
	if builtin := phonePushRole(*role.Builtin); knownPhonePushRole(builtin) {
		return builtin
	}
	return phonePushRoleOther
}

func homeGatewayPushRules(rules phonePushRules) *homegateway.HomeGatewayPushRules {
	out := &homegateway.HomeGatewayPushRules{Notify: homegateway.HomeGatewayPushNotifyRoles, Roles: []string{}, AsksAlways: rules.asksAlways}
	switch value := rules.rolesValue(); value {
	case phonePushRolesAll:
		out.Notify = homegateway.HomeGatewayPushNotifyAll
	case phonePushRolesNone:
		out.Notify = homegateway.HomeGatewayPushNotifyNone
	default:
		out.Roles = strings.Split(value, ",")
	}
	return out
}

func parseHomeGatewayPushRules(wire homegateway.HomeGatewayPushRules) (phonePushRules, error) {
	switch wire.Notify {
	case homegateway.HomeGatewayPushNotifyAll:
		return phonePushRules{everyRole: true, asksAlways: wire.AsksAlways}, nil
	case homegateway.HomeGatewayPushNotifyNone:
		return phonePushRules{roles: map[phonePushRole]bool{}, asksAlways: wire.AsksAlways}, nil
	case homegateway.HomeGatewayPushNotifyRoles:
		rules := phonePushRules{roles: map[phonePushRole]bool{}, asksAlways: wire.AsksAlways}
		for _, raw := range wire.Roles {
			role := phonePushRole(strings.ToLower(strings.TrimSpace(raw)))
			if !knownPhonePushRole(role) {
				return phonePushRules{}, fmt.Errorf("%s is a list of %s; %q is not one of them", setting.PhonePushRoles.Key, phonePushRoleList(), raw)
			}
			rules.roles[role] = true
		}
		return rules, nil
	default:
		return phonePushRules{}, fmt.Errorf("notify is all, none or roles, not %q", wire.Notify)
	}
}

func (d *Daemon) setPhonePushRules(profileID string, wire homegateway.HomeGatewayPushRules) error {
	rules, err := parseHomeGatewayPushRules(wire)
	if err != nil {
		return err
	}
	asks := map[bool]string{true: "on", false: "off"}[rules.asksAlways]
	if err := d.store.SetProfileSettings(
		profileID,
		[]store.ProfileSettingChange{
			{Key: setting.PhonePushRoles.Key, Value: rules.rolesValue()},
			{Key: setting.PhonePushAsksAlways.Key, Value: asks},
		},
		busFact(FactSettingChanged, setting.PhonePushRoles.Key),
		busFact(FactSettingChanged, setting.PhonePushAsksAlways.Key),
	); err != nil {
		return err
	}
	d.announceCommitted()
	return nil
}
