package keychain

import (
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"strings"

	"github.com/SolenesInc/go-keyring"
	"github.com/victorarias/attn/internal/config"
)

const service = "attn"

type items interface {
	Set(service, user, secret string) error
	Get(service, user string) (string, error)
	Delete(service, user string) error
}

// Keychain holds one daemon's secrets in this machine's keychain, each in an item named by the daemon's id and the
// setting's key, so two instances on one machine keep separate items.
type Keychain struct {
	items  items
	daemon string
}

// Find returns this machine's keychain, holding the items of daemonID, and false when the machine has none: on
// macOS the login Keychain, on Linux a Secret Service the session bus has or can start.
func Find(daemonID string) (Keychain, bool) {
	switch served := os.Getenv(config.TestKeychainEnv); served {
	case "":
	case config.NoKeychain:
		return Keychain{}, false
	default:
		items := servedItems{url: strings.TrimRight(served, "/")}
		return Keychain{items, daemonID}, items.present()
	}
	if !systemHasKeychain() {
		return Keychain{}, false
	}
	return Keychain{systemItems{}, daemonID}, true
}

func (k Keychain) user(key string) string { return k.daemon + "/" + key }

func (k Keychain) Get(key string) (string, error) {
	value, err := k.items.Get(service, k.user(key))
	if errors.Is(err, keyring.ErrNotFound) {
		return "", fmt.Errorf("the keychain has no item for %s", key)
	}
	return value, err
}

func (k Keychain) Set(key, value string) error {
	return k.items.Set(service, k.user(key), value)
}

// Delete removes the item of key, and succeeds when there is none.
func (k Keychain) Delete(key string) error {
	if err := k.items.Delete(service, k.user(key)); err != nil && !errors.Is(err, keyring.ErrNotFound) {
		return err
	}
	return nil
}

type systemItems struct{}

func (systemItems) Set(service, user, secret string) error   { return keyring.Set(service, user, secret) }
func (systemItems) Get(service, user string) (string, error) { return keyring.Get(service, user) }
func (systemItems) Delete(service, user string) error        { return keyring.Delete(service, user) }

// servedItems are the items of a test's fake keychain, served over HTTP at the URL in config.TestKeychainEnv.
type servedItems struct{ url string }

func (s servedItems) present() bool {
	resp, err := http.Get(s.url)
	if err != nil {
		return false
	}
	resp.Body.Close()
	return resp.StatusCode == http.StatusOK
}

func (s servedItems) item(service, user string) string {
	return s.url + "/item?" + url.Values{"service": {service}, "user": {user}}.Encode()
}

func (s servedItems) do(method, service, user, body string) (string, error) {
	req, err := http.NewRequest(method, s.item(service, user), strings.NewReader(body))
	if err != nil {
		return "", err
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	answer, err := io.ReadAll(resp.Body)
	switch {
	case err != nil:
		return "", err
	case resp.StatusCode == http.StatusNotFound:
		return "", keyring.ErrNotFound
	case resp.StatusCode != http.StatusOK:
		return "", errors.New(string(answer))
	}
	return string(answer), nil
}

func (s servedItems) Set(service, user, secret string) error {
	_, err := s.do(http.MethodPut, service, user, secret)
	return err
}

func (s servedItems) Get(service, user string) (string, error) {
	return s.do(http.MethodGet, service, user, "")
}

func (s servedItems) Delete(service, user string) error {
	_, err := s.do(http.MethodDelete, service, user, "")
	return err
}
