package diag

import "testing"

func TestChromiumHelpersAreGroupedByTheRoleChromiumStartedThemFor(t *testing.T) {
	helper := "/Applications/attn.app/Contents/Frameworks/attn-app Helper.app/Contents/MacOS/attn-app Helper"
	for _, tc := range []struct {
		name string
		args []string
		role string
	}{
		{"renderer", []string{helper, "--type=renderer", "--lang=en-US"}, RoleChromiumRenderer},
		{"gpu", []string{helper, "--type=gpu-process", "--gpu-recent-crash-count=0"}, RoleChromiumGPU},
		{"network", []string{helper, "--type=utility", "--utility-sub-type=network.mojom.NetworkService"}, RoleChromiumNetwork},
		{"storage", []string{helper, "--type=utility", "--utility-sub-type=storage.mojom.StorageService"}, RoleChromiumStorage},
		{"another utility", []string{helper, "--type=utility", "--utility-sub-type=audio.mojom.AudioService"}, RoleChromiumUtility},
		{"utility with no service", []string{helper, "--type=utility"}, RoleChromiumUtility},
		{"sub-type before type", []string{helper, "--utility-sub-type=network.mojom.NetworkService", "--type=utility"}, RoleChromiumNetwork},
		{"not a helper", []string{"/bin/zsh", "-l"}, ""},
		{"no arguments", nil, ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			role, ok := chromiumRole(tc.args)
			if role != tc.role || ok != (tc.role != "") {
				t.Fatalf("chromiumRole(%q) = %q, %v; want %q", tc.args, role, ok, tc.role)
			}
		})
	}
}
