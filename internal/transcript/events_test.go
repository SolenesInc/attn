package transcript

import (
	"strings"
	"testing"
)

func TestRedactTextCoversCredentialForms(t *testing.T) {
	input := strings.Join([]string{
		"Authorization: Bearer abc.def.ghi",
		"password=hunter2",
		"github_pat_abcdefghijklmnopqrstuvwxyz",
		"https://user:password@example.com/repo.git",
		"-----BEGIN PRIVATE KEY-----\nprivate material\n-----END PRIVATE KEY-----",
	}, "\n")
	got := RedactText(input)
	for _, secret := range []string{"abc.def.ghi", "hunter2", "github_pat_abcdefghijklmnopqrstuvwxyz", "password@example.com", "private material"} {
		if strings.Contains(got, secret) {
			t.Fatalf("secret %q remains in %q", secret, got)
		}
	}
}
