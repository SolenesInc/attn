package keychain

import (
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"runtime"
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

type Keychain struct {
	items  items
	daemon string
}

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

// The status security(1) exits with when no entry matches (macOS 27.2).
const securityNotFound = 44

// ForgetInstanceBrowser deletes the entry in which a named instance's macOS app keeps the key of its Chromium cookies
// (chromium_keychain_service in native/crates/attn-app/src/instance.rs). It never touches the default instance's.
func ForgetInstanceBrowser(instance string) error {
	if instance == "" || runtime.GOOS != "darwin" || os.Getenv(config.TestKeychainEnv) != "" {
		return nil
	}
	err := exec.Command("/usr/bin/security", "delete-generic-password",
		"-s", "attn-"+instance+" Safe Storage", "-a", service).Run()
	var exit *exec.ExitError
	if errors.As(err, &exit) && exit.ExitCode() == securityNotFound {
		return nil
	}
	return err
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
