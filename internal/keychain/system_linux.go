package keychain

import (
	"slices"

	ss "github.com/SolenesInc/go-keyring/secret_service"
	dbus "github.com/godbus/dbus/v5"
)

const secretService = "org.freedesktop.secrets"

// systemHasKeychain asks the session bus whether a Secret Service owns its name, or can be started for it. It reaches
// the bus only at the address go-keyring's SessionBusAddress allows, which never starts a bus and is never a network.
func systemHasKeychain() bool {
	address, err := ss.SessionBusAddress()
	if err != nil {
		return false
	}
	conn, err := dbus.Connect(address)
	if err != nil {
		return false
	}
	defer conn.Close()
	bus := conn.BusObject()
	var owned bool
	if bus.Call("org.freedesktop.DBus.NameHasOwner", 0, secretService).Store(&owned) == nil && owned {
		return true
	}
	var activatable []string
	if bus.Call("org.freedesktop.DBus.ListActivatableNames", 0).Store(&activatable) != nil {
		return false
	}
	return slices.Contains(activatable, secretService)
}
