package ghosttyvt_test

import (
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"
)

var (
	buildTuplePattern    = regexp.MustCompile(`\(([a-z0-9]+)\s*&&\s*([a-z0-9]+)\)`)
	scriptPlatformsLine  = regexp.MustCompile(`(?m)^VT_PLATFORMS=\(([^)]+)\)`)
	makefileNativeLibs   = regexp.MustCompile(`(?m)^NATIVE_VT_LIBS\s*:=.*libghostty-vt\.a,([^)]+)\)`)
	makefilePlatformFilt = regexp.MustCompile(`(?m)^ifeq \(\$\(filter \$\(VT_PLATFORM\),([^)]+)\),\)`)
)

func TestGhosttyVTPlatformsStayAligned(t *testing.T) {
	root := filepath.Join("..", "..")
	goSource := mustRead(t, filepath.Join(root, "internal", "ghosttyvt", "ghosttyvt.go"))
	goBuildLine, _, _ := strings.Cut(goSource, "\n")
	var goPlatforms []string
	for _, m := range buildTuplePattern.FindAllStringSubmatch(goBuildLine, -1) {
		goPlatforms = append(goPlatforms, m[1]+"_"+m[2])
	}
	slices.Sort(goPlatforms)

	script := mustRead(t, filepath.Join(root, "scripts", "lib", "libghostty-vt.sh"))
	scriptPlatforms := sortedFields(t, "scripts/lib/libghostty-vt.sh VT_PLATFORMS", scriptPlatformsLine, script)

	makefile := mustRead(t, filepath.Join(root, "Makefile"))
	makeLibs := sortedFields(t, "Makefile NATIVE_VT_LIBS", makefileNativeLibs, makefile)
	makeFilter := sortedFields(t, "Makefile VT_PLATFORM filter", makefilePlatformFilt, makefile)

	if len(goPlatforms) == 0 {
		t.Fatalf("found no platforms in internal/ghosttyvt/ghosttyvt.go build tag: %q", goBuildLine)
	}
	if !slices.Equal(goPlatforms, scriptPlatforms) {
		t.Errorf("ghosttyvt.go platforms %v != libghostty-vt.sh %v", goPlatforms, scriptPlatforms)
	}
	if !slices.Equal(goPlatforms, makeLibs) {
		t.Errorf("ghosttyvt.go platforms %v != Makefile NATIVE_VT_LIBS %v", goPlatforms, makeLibs)
	}
	if !slices.Equal(goPlatforms, makeFilter) {
		t.Errorf("ghosttyvt.go platforms %v != Makefile VT_PLATFORM filter %v", goPlatforms, makeFilter)
	}
}

func sortedFields(t *testing.T, label string, pattern *regexp.Regexp, src string) []string {
	t.Helper()
	m := pattern.FindStringSubmatch(src)
	if len(m) < 2 {
		t.Fatalf("could not match %s", label)
	}
	fields := strings.Fields(m[1])
	slices.Sort(fields)
	return fields
}

func mustRead(t *testing.T, path string) string {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read %s: %v", path, err)
	}
	return string(data)
}
