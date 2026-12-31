package main

import (
	"reflect"
	"strings"
	"testing"
	"time"
)

func TestChangedSelectsOnlyTheTestsTheDiffTouches(t *testing.T) {
	baseGo := `package p

import "testing"

const fixture = ` + "`\nfunc TestInsideRawString(t *testing.T) {}\n`" + `

func helper() string {
	return "v1"
}

func TestMain(m *testing.M) {}

func Testlowercase(t *testing.T) {}

func TestFirst(t *testing.T) {
	script := ` + "`\nfunction f() {\n}\n`" + `
	_ = script
	t.Log("after raw brace")
}

func TestOldName(t *testing.T) {
	t.Log("old")
}

func TestUntouched(t *testing.T) {}
`
	baseTW := `fn helper() -> usize {
    1
}

#[test]
fn wakes() {
    let n = 1;
    assert_eq!(n, 1);
}

#[test]
#[ignore = "slow"]
fn sleeps() {
    let n = 1;
    assert_eq!(n, 1);
}
`
	cases := []struct {
		name  string
		files map[string]string
		env   []string
		want  []string
	}{
		{
			name: "helper, TestMain, lowercase, raw string, testdata and testworld helper choose nothing",
			files: map[string]string{
				"p/p_test.go": strings.NewReplacer(
					`"v1"`, `"v2"`,
					`TestMain(m *testing.M) {}`, `TestMain(m *testing.M) { _ = m }`,
					`Testlowercase(t *testing.T) {}`, `Testlowercase(t *testing.T) { _ = t }`,
					`TestInsideRawString(t *testing.T) {}`, `TestInsideRawString(t *testing.T) { edited }`,
				).Replace(baseGo),
				"p/testdata/fixture/f_test.go":        "package fixture\n\nimport \"testing\"\n\nfunc TestFixture(t *testing.T) {}\n",
				"rust/attn-testworld/tests/wire/s.rs": strings.Replace(baseTW, "1\n}", "2\n}", 1),
			},
			env:  []string{"GOOS=linux", "GOARCH=amd64"},
			want: nil,
		},
		{
			name: "edit after raw brace, renamed test, and testworld test with attribute",
			files: map[string]string{
				"p/p_test.go": strings.NewReplacer(
					`t.Log("after raw brace")`, `t.Log("edited")`,
					`func TestOldName`, `func TestNewName`,
				).Replace(baseGo),
				"rust/attn-testworld/tests/wire/s.rs": strings.Replace(baseTW, "let n = 1;\n    assert_eq!(n, 1);\n}\n", "let n = 2;\n    assert_eq!(n, 2);\n}\n", 1),
			},
			env: []string{"GOOS=linux", "GOARCH=amd64"},
			want: []string{
				"cargo attn-testworld --test wire s::wakes",
				"go ./p TestFirst",
				"go ./p TestNewName",
			},
		},
		{
			name: "build-constrained files follow GOOS and GOARCH and skip inactive tags",
			files: map[string]string{
				"p/only_darwin_test.go": "package p\n\nimport \"testing\"\n\nfunc TestDarwinSuffix(t *testing.T) { _ = t }\n",
				"p/darwin_tag_test.go":  "//go:build darwin\n\npackage p\n\nimport \"testing\"\n\nfunc TestDarwinTag(t *testing.T) { _ = t }\n",
				"p/tagged_test.go":      "//go:build realclaude\n\npackage p\n\nimport \"testing\"\n\nfunc TestRealClaude(t *testing.T) { _ = t }\n",
			},
			env:  []string{"GOOS=linux", "GOARCH=amd64"},
			want: nil,
		},
		{
			name: "darwin build-constrained files select on darwin",
			files: map[string]string{
				"p/only_darwin_test.go": "package p\n\nimport \"testing\"\n\nfunc TestDarwinSuffix(t *testing.T) { _ = t }\n",
				"p/darwin_tag_test.go":  "//go:build darwin\n\npackage p\n\nimport \"testing\"\n\nfunc TestDarwinTag(t *testing.T) { _ = t }\n",
				"p/tagged_test.go":      "//go:build realclaude\n\npackage p\n\nimport \"testing\"\n\nfunc TestRealClaude(t *testing.T) { _ = t }\n",
			},
			env:  []string{"GOOS=darwin", "GOARCH=arm64"},
			want: []string{"go ./p TestDarwinSuffix", "go ./p TestDarwinTag"},
		},
		{
			name: "deleting a test after an untouched test does not select the untouched test",
			files: map[string]string{
				"p/p_test.go": strings.Replace(baseGo, "\nfunc TestUntouched(t *testing.T) {}\n", "", 1),
			},
			env:  []string{"GOOS=linux", "GOARCH=amd64"},
			want: nil,
		},
		{
			name: "deleting a line inside a test selects that test",
			files: map[string]string{
				"p/p_test.go": strings.Replace(baseGo, "\tt.Log(\"after raw brace\")\n", "", 1),
			},
			env:  []string{"GOOS=linux", "GOARCH=amd64"},
			want: []string{"go ./p TestFirst"},
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			repo := newCheckout(t)
			start := time.Now().Add(-time.Hour).Truncate(time.Second)
			repo.write("p/p_test.go", baseGo)
			repo.write("p/only_darwin_test.go", "package p\n\nimport \"testing\"\n\nfunc TestDarwinSuffix(t *testing.T) {}\n")
			repo.write("p/darwin_tag_test.go", "//go:build darwin\n\npackage p\n\nimport \"testing\"\n\nfunc TestDarwinTag(t *testing.T) {}\n")
			repo.write("p/tagged_test.go", "//go:build realclaude\n\npackage p\n\nimport \"testing\"\n\nfunc TestRealClaude(t *testing.T) {}\n")
			repo.write("rust/attn-testworld/tests/wire/s.rs", baseTW)
			repo.commit("base", start)

			repo.git("checkout", "-q", "-b", "change")
			for path, content := range tc.files {
				repo.write(path, content)
			}
			repo.commit("change", start.Add(time.Minute))

			cmd := repo.command(repo.dir, "changed", "--main", "main")
			cmd.Env = append(cmd.Env, tc.env...)
			out, err := cmd.Output()
			if err != nil {
				t.Fatalf("changed failed: %v", err)
			}
			var got []string
			for _, line := range strings.Split(strings.TrimSpace(string(out)), "\n") {
				if line != "" {
					got = append(got, line)
				}
			}
			if !reflect.DeepEqual(got, tc.want) {
				t.Fatalf("changed = %v, want %v", got, tc.want)
			}
		})
	}
}
