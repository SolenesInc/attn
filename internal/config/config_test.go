package config

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestValidateInstance_RejectsBadNames(t *testing.T) {
	cases := []string{
		"has space",
		"has/slash",
		"with.dot",
		"-leadingdash",
		"UPPER_CASE_UNDERSCORE",
		strings.Repeat("a", 17),
	}
	for _, bad := range cases {
		t.Run(bad, func(t *testing.T) {
			t.Setenv("ATTN_INSTANCE", bad)
			if err := ValidateInstance(); err == nil {
				t.Errorf("ValidateInstance() accepted %q, expected error", bad)
			}
			if got := Instance(); got != "" {
				t.Errorf("Instance() = %q for invalid input %q, want empty", got, bad)
			}
		})
	}
}

func TestInstanceDerivation_DefaultAndDev(t *testing.T) {
	cases := []struct {
		instance                  string
		bundleID, appName, scheme string
	}{
		{"", "com.attn.manager", "attn", "attn"},
		{"default", "com.attn.manager", "attn", "attn"},
		{"dev", "com.attn.manager.dev", "attn-dev", "attn-dev"},
		{"agent7", "com.attn.manager.agent7", "attn-agent7", "attn-agent7"},
	}
	for _, tc := range cases {
		t.Run("instance="+tc.instance, func(t *testing.T) {
			if got := BundleIdentifierForInstance(tc.instance); got != tc.bundleID {
				t.Errorf("BundleIdentifierForInstance(%q) = %q, want %q", tc.instance, got, tc.bundleID)
			}
			if got := AppNameForInstance(tc.instance); got != tc.appName {
				t.Errorf("AppNameForInstance(%q) = %q, want %q", tc.instance, got, tc.appName)
			}
			if got := DeepLinkSchemeForInstance(tc.instance); got != tc.scheme {
				t.Errorf("DeepLinkSchemeForInstance(%q) = %q, want %q", tc.instance, got, tc.scheme)
			}
		})
	}
}

func TestAppLockPathSitsOutsideEveryTreeCleanRemoves(t *testing.T) {
	home, err := os.UserHomeDir()
	if err != nil {
		t.Skip("no home dir")
	}
	for _, instance := range []string{"", "dev", "agent7"} {
		lock := AppLockPathForInstance(instance)
		label := instance
		if label == "" {
			label = "default"
		}
		if want := filepath.Join(home, ".attn.locks", "app-"+label+".lock"); lock != want {
			t.Errorf("AppLockPathForInstance(%q) = %q, want %q", instance, lock, want)
		}
		for _, tree := range []string{DataDirForInstance(instance), AppPathForInstance(instance), AppLocalDataDirForInstance(instance)} {
			if strings.HasPrefix(lock, tree+string(filepath.Separator)) {
				t.Errorf("AppLockPathForInstance(%q) = %q, which clean removes with %q", instance, lock, tree)
			}
		}
	}
}
