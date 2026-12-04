package keychain

import (
	"context"
	"slices"
	"time"

	ss "github.com/SolenesInc/go-keyring/secret_service"
	dbus "github.com/godbus/dbus/v5"
)

const (
	secretService = "org.freedesktop.secrets"
	// A healthy session D-Bus answers NameHasOwner in milliseconds; 5 s is a tripwire for a wedged bus.
	dbusProbeTimeout = 5 * time.Second
)

// systemHasKeychain asks the session bus whether a Secret Service owns its name, or can be started for it. It reaches
// the bus only at the address go-keyring's SessionBusAddress allows, which never starts a bus and is never a network.
func systemHasKeychain() bool {
	address, err := ss.SessionBusAddress()
	if err != nil {
		return false
	}
	ctx, cancel := context.WithTimeout(context.Background(), dbusProbeTimeout)
	defer cancel()
	conn, err := dbus.Dial(address)
	if err != nil {
		return false
	}
	stop := context.AfterFunc(ctx, func() { _ = conn.Close() })
	defer stop()
	defer conn.Close()
	if err := conn.Auth(nil); err != nil {
		return false
	}
	if err := conn.Hello(); err != nil {
		return false
	}
	bus := conn.BusObject()
	var owned bool
	if bus.CallWithContext(ctx, "org.freedesktop.DBus.NameHasOwner", 0, secretService).Store(&owned) == nil && owned {
		return true
	}
	var activatable []string
	if bus.CallWithContext(ctx, "org.freedesktop.DBus.ListActivatableNames", 0).Store(&activatable) != nil {
		return false
	}
	return slices.Contains(activatable, secretService)
}
