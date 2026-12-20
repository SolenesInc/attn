package bridge

import (
	"crypto/ed25519"
	"crypto/mldsa"
	"crypto/x509"
	"encoding/pem"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"

	"golang.org/x/crypto/ssh"
)

var hostKeyFile sync.Mutex

func PublicHostKey(path string) (string, error) {
	keys, err := hostKeys(path)
	if err != nil {
		return "", err
	}
	return authorizedKey(keys.mldsa.PublicKey()), nil
}

type bridgeHostKeys struct {
	mldsa   ssh.Signer
	ed25519 ssh.Signer
	pkcs8   [][]byte
}

func (k bridgeHostKeys) signers() []ssh.Signer {
	if k.ed25519 == nil {
		return []ssh.Signer{k.mldsa}
	}
	return []ssh.Signer{k.mldsa, k.ed25519}
}

func authorizedKey(key ssh.PublicKey) string {
	return strings.TrimSpace(string(ssh.MarshalAuthorizedKey(key)))
}

func hostKeys(path string) (bridgeHostKeys, error) {
	hostKeyFile.Lock()
	defer hostKeyFile.Unlock()
	data, err := os.ReadFile(path)
	if err != nil && !os.IsNotExist(err) {
		return bridgeHostKeys{}, err
	}
	var keys bridgeHostKeys
	for rest := data; ; {
		var block *pem.Block
		if block, rest = pem.Decode(rest); block == nil {
			break
		}
		raw, err := ssh.ParseRawPrivateKey(pem.EncodeToMemory(block))
		if err != nil {
			return bridgeHostKeys{}, fmt.Errorf("bridge host key %s: %w", path, err)
		}
		if key, ok := raw.(*ed25519.PrivateKey); ok {
			raw = *key
		}
		signer, err := ssh.NewSignerFromKey(raw)
		if err != nil {
			return bridgeHostKeys{}, fmt.Errorf("bridge host key %s: %w", path, err)
		}
		der, err := x509.MarshalPKCS8PrivateKey(raw)
		if err != nil {
			return bridgeHostKeys{}, fmt.Errorf("bridge host key %s: %w", path, err)
		}
		keys.pkcs8 = append(keys.pkcs8, der)
		switch signer.PublicKey().Type() {
		case ssh.KeyAlgoMLDSA65:
			keys.mldsa = signer
		case ssh.KeyAlgoED25519:
			keys.ed25519 = signer
		default:
			return bridgeHostKeys{}, fmt.Errorf("bridge host key %s holds an unexpected %s key", path, signer.PublicKey().Type())
		}
	}
	if keys.mldsa != nil {
		return keys, nil
	}
	key, err := mldsa.GenerateKey(mldsa.MLDSA65())
	if err != nil {
		return bridgeHostKeys{}, err
	}
	der, err := x509.MarshalPKCS8PrivateKey(key)
	if err != nil {
		return bridgeHostKeys{}, err
	}
	if err := replaceFile(path, append(data, pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: der})...)); err != nil {
		return bridgeHostKeys{}, err
	}
	keys.pkcs8 = append(keys.pkcs8, der)
	keys.mldsa, err = ssh.NewSignerFromKey(key)
	return keys, err
}

func replaceFile(path string, data []byte) error {
	file, err := os.CreateTemp(filepath.Dir(path), ".bridge-host-key-")
	if err != nil {
		return fmt.Errorf("create bridge host key: %w", err)
	}
	defer os.Remove(file.Name())
	_, writeErr := file.Write(data)
	closeErr := file.Close()
	if writeErr != nil {
		return writeErr
	}
	if closeErr != nil {
		return closeErr
	}
	return os.Rename(file.Name(), path)
}

func hostKeyAlgorithms(pinned string) []string {
	if key, _, _, _, err := ssh.ParseAuthorizedKey([]byte(pinned)); err == nil && key.Type() == ssh.KeyAlgoED25519 {
		return []string{ssh.KeyAlgoED25519, ssh.KeyAlgoMLDSA65}
	}
	return []string{ssh.KeyAlgoMLDSA65, ssh.KeyAlgoED25519}
}

func handedOverKey(authenticated, handedOver string) (string, bool) {
	old, _, _, _, err := ssh.ParseAuthorizedKey([]byte(authenticated))
	if err != nil || old.Type() != ssh.KeyAlgoED25519 {
		return "", false
	}
	key, _, _, _, err := ssh.ParseAuthorizedKey([]byte(handedOver))
	if err != nil || key.Type() != ssh.KeyAlgoMLDSA65 {
		return "", false
	}
	return authorizedKey(key), true
}
