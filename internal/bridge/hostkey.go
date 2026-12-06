package bridge

import (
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

// hostKeyFile serializes this process's reads and first writes of the host key file, so concurrent first starts of
// the bridge socket and a reverse bridge cannot each serve a key the other replaced on disk.
var hostKeyFile sync.Mutex

// PublicHostKey is the public half of the bridge host key at path, as a peer that meets it pins it.
func PublicHostKey(path string) (string, error) {
	keys, err := hostKeys(path)
	if err != nil {
		return "", err
	}
	return authorizedKey(keys.mldsa.PublicKey()), nil
}

// bridgeHostKeys are the keys an outpost proves itself with. ed25519 is set only on a machine paired by a build
// before ML-DSA, so a home that still pins it can authenticate it once and learn mldsa from its hello.
type bridgeHostKeys struct {
	mldsa   ssh.Signer
	ed25519 ssh.Signer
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
		signer, err := ssh.ParsePrivateKey(pem.EncodeToMemory(block))
		if err != nil {
			return bridgeHostKeys{}, fmt.Errorf("bridge host key %s: %w", path, err)
		}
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

// hostKeyAlgorithms are the host key algorithms a home asks of a peer whose pin, if any, is pinned, in its order of
// preference. A peer pinned to Ed25519 proves that key, and its hello hands over the ML-DSA key to pin next; one that
// holds only ML-DSA proves that, and meets the changed-key refusal.
func hostKeyAlgorithms(pinned string) []string {
	if key, _, _, _, err := ssh.ParseAuthorizedKey([]byte(pinned)); err == nil && key.Type() == ssh.KeyAlgoED25519 {
		return []string{ssh.KeyAlgoED25519, ssh.KeyAlgoMLDSA65}
	}
	return []string{ssh.KeyAlgoMLDSA65, ssh.KeyAlgoED25519}
}

// handedOverKey is the ML-DSA key a peer's hello hands over when the session authenticated its Ed25519 key.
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
