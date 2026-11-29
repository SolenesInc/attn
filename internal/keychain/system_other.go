//go:build !linux && !darwin

package keychain

func systemHasKeychain() bool { return false }
