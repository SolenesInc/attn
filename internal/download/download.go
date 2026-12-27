// Package download fetches the programs attn installs on demand: an archive pinned by its digest, unpacked into a
// staging folder that replaces the program's folder only once it is whole.
package download

// Archive is one platform's download: where it is, and its digest as "<algorithm>:<hex>".
type Archive struct {
	URL    string `json:"url"`
	Digest string `json:"digest"`
}
