package rustvalues

import (
	"encoding/json"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/outpostbuild"
	"github.com/victorarias/attn/internal/outpostssh"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/selfupdate"
)

type linkValues struct {
	Kinds     []kindOfInstall      `json:"kinds"`
	Newer     map[string]string    `json:"newer"`
	Addresses [][4]string          `json:"addresses"`
	Targets   [][4]string          `json:"targets"`
	Folders   []folderOfBuild      `json:"folders"`
	Sources   []readSource         `json:"sources"`
	Markers   [][3]string          `json:"markers"`
	Failures  [][3]string          `json:"failures"`
	Durations [][3]string          `json:"durations"`
	Masters   []master             `json:"masters"`
	Messages  map[string][2]string `json:"messages"`
}

type kindOfInstall struct {
	Facts   selfupdate.Facts
	Kind    selfupdate.Kind
	Label   string
	Gets    bool
	Refusal string
}

type folderOfBuild struct {
	Build            bridge.Build
	Platform, Folder string
}

type readSource struct {
	Text, Name string
	Found      bool
}

type master struct {
	Instance, ID, Destination, Path string
	Command                         []string
}

func installs() (said []kindOfInstall) {
	app, binary := "/Applications/attn.app/Contents/MacOS/attnd", "/usr/bin/attnd"
	for _, facts := range []selfupdate.Facts{
		{Channel: "release", Executable: app}, {Channel: "release", Executable: binary}, {Channel: "source", Executable: app},
		{Channel: "source", Instance: "check"}, {Channel: "release", Instance: "check", Enrolled: true}, {}, {Channel: "a \"b\"\n"},
	} {
		install := selfupdate.Detect(facts)
		said = append(said, kindOfInstall{facts, install.Kind, install.Kind.Label(), install.GetsReleases(), install.RefusalNamingChannel().Error()})
	}
	return said
}

func newer() map[string]string {
	versions := []string{"", "1.2.3", "v1.2.3", " 1.2.3\n", "1.2.3-rc.1", "1.2.3+x", "1.2.3x", "1.2", "1.2.3.4", "01.2.3", "1.10.0", "1.9.9", "2.0.0", "vv1.2.3", "1..3", "1.2.3-\nx", "9223372036854775807.0.0", "9223372036854775808.0.0", "-1.2.3", "1.2.3-", "1.2.+3", "１.2.3"}
	said := map[string]string{}
	for _, current := range versions {
		var than strings.Builder
		for _, candidate := range versions {
			if selfupdate.IsNewer(current, candidate) {
				than.WriteByte('1')
			} else {
				than.WriteByte('0')
			}
		}
		said[current] = than.String()
	}
	return said
}

func sources(t *testing.T, dir string) (said []readSource) {
	build := bridge.Build{Version: "1", SourceFingerprint: "git:<a>", ProtocolVersion: "p"}
	if err := outpostbuild.WriteSource(dir, outpostbuild.Source{Build: build, MachineID: "m", Name: "n & é"}); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, "build-source.json")
	written, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	whole := string(written)
	for _, text := range []string{whole, strings.Replace(whole, `"m"`, `""`, 1), strings.Replace(whole, `"1"`, `"2"`, 1), "{}", "null", "[]", whole[:20], whole + "x", " " + whole + "\n", strings.Replace(whole, `"m"`, `7`, 1), strings.Replace(whole, "{", `{"more":[{}],`, 1)} {
		if err := os.WriteFile(path, []byte(text), 0o600); err != nil {
			t.Fatal(err)
		}
		source, found := outpostbuild.SourceOf(dir, build)
		said = append(said, readSource{text, source.Name, found})
	}
	return said
}

func markers(t *testing.T, dir string) (said [][3]string) {
	now := time.Unix(1_700_000_000, 0)
	for _, reason := range []string{"updating to 1.2.3", " \n padded\t\n", ""} {
		for _, ago := range []string{"0s", "499ms", "500ms", "1.5s", "61m1s", "-499ms", "-500ms", "-90s", "50h"} {
			if err := selfupdate.WriteRestartMarker(dir, reason); err != nil {
				t.Fatal(err)
			}
			since, err := time.ParseDuration(ago)
			if err != nil {
				t.Fatal(err)
			}
			if err := os.Chtimes(selfupdate.RestartMarkerPath(dir), now, now.Add(-since)); err != nil {
				t.Fatal(err)
			}
			said = append(said, [3]string{reason, ago, selfupdate.RestartMarkerText(dir, now)})
		}
	}
	return said
}

func failures(t *testing.T, dir string) (said [][3]string) {
	path := filepath.Join(dir, "update-failure.json")
	if err := selfupdate.WriteFailure(dir, selfupdate.Failure{Run: "r", Cause: "it <broke> & \"so\""}); err != nil {
		t.Fatal(err)
	}
	written, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	for _, text := range []string{string(written), "{}", `{"run":null,"cause":"c"}`, "", "x"} {
		for _, run := range []string{"r", ""} {
			if err := os.WriteFile(path, []byte(text), 0o600); err != nil {
				t.Fatal(err)
			}
			said = append(said, [3]string{text, run, selfupdate.TakeFailure(dir, run)})
		}
	}
	return said
}

func masters() (said []master) {
	for _, of := range []master{{Instance: "", ID: "0123-4567-89ab-cdef", Destination: "me@box"}, {Instance: "check", ID: "0123456789abc", Destination: "ssh://me@box:22"}} {
		of.Path = outpostssh.ControlPath(of.Instance, of.ID)
		of.Command = outpostssh.For(of.Destination, of.Path, of.Instance).MasterCommand()
		said = append(said, of)
	}
	return said
}

// fillMessage gives every field a value, or with whole false only the lists that the schema requires.
func fillMessage(value reflect.Value, whole bool) {
	switch value.Kind() {
	case reflect.Struct:
		if value.Type() == reflect.TypeFor[time.Time]() {
			value.Set(reflect.ValueOf(time.Date(2026, 1, 2, 3, 4, 5, 60, time.UTC)))
			return
		}
		for i := range value.NumField() {
			if whole || !strings.Contains(value.Type().Field(i).Tag.Get("json"), "omit") {
				fillMessage(value.Field(i), whole)
			}
		}
	case reflect.Pointer:
		value.Set(reflect.New(value.Type().Elem()))
		fillMessage(value.Elem(), whole)
	case reflect.Slice:
		value.Set(reflect.MakeSlice(value.Type(), 0, 1))
		if whole {
			item := reflect.New(value.Type().Elem()).Elem()
			fillMessage(item, true)
			value.Set(reflect.Append(value, item))
		}
	case reflect.Map:
		value.Set(reflect.MakeMap(value.Type()))
		if whole {
			item := reflect.New(value.Type().Elem()).Elem()
			fillMessage(item, true)
			value.SetMapIndex(reflect.ValueOf("<k>").Convert(value.Type().Key()), item)
		}
	case reflect.Interface:
		value.Set(reflect.ValueOf(map[string]any{"b": []any{nil, true}, "a": "<&>"}))
	case reflect.String:
		if whole {
			value.SetString("a <b> & é" + string(rune(0x2028)))
		}
	case reflect.Int, reflect.Int64, reflect.Int32:
		if whole {
			value.SetInt(-7)
		}
	case reflect.Float64:
		if whole {
			value.SetFloat(1.5e-7)
		}
	case reflect.Bool:
		value.SetBool(whole)
	default:
		panic("no value for a " + value.Kind().String())
	}
}

func messages(t *testing.T) map[string][2]string {
	file, err := parser.ParseFile(token.NewFileSet(), "../protocol/homegateway/generated.go", nil, 0)
	if err != nil {
		t.Fatal(err)
	}
	var declared, known []string
	for _, declaration := range file.Decls {
		of, ok := declaration.(*ast.GenDecl)
		if !ok || of.Tok != token.TYPE {
			continue
		}
		for _, spec := range of.Specs {
			if named := spec.(*ast.TypeSpec); reflect.TypeOf(named.Type) == reflect.TypeFor[*ast.StructType]() {
				declared = append(declared, named.Name.Name)
			}
		}
	}
	said := map[string][2]string{}
	for _, message := range gatewayMessages {
		of := reflect.TypeOf(message)
		var both [2]string
		for i, whole := range []bool{true, false} {
			value := reflect.New(of).Elem()
			fillMessage(value, whole)
			text, err := json.Marshal(value.Interface())
			if err != nil {
				t.Fatal(err)
			}
			both[i] = string(text)
		}
		known = append(known, of.Name())
		said[of.Name()] = both
	}
	slices.Sort(declared)
	slices.Sort(known)
	if !slices.Equal(declared, known) {
		t.Fatalf("gatewayMessages names %v, and the package declares %v", known, declared)
	}
	return said
}

func TestTheRustDaemonsLinksAnswerAsGos(t *testing.T) {
	t.Setenv("ATTN_HARNESS_DATA_DIR", "/data")
	t.Setenv("ATTN_HARNESS_CONTROL_ROOT", "/control/")
	dir := t.TempDir()
	values := linkValues{Kinds: installs(), Newer: newer(), Sources: sources(t, dir), Markers: markers(t, dir), Failures: failures(t, dir), Masters: masters(), Messages: messages(t)}
	for _, source := range []string{"https://x/releases/download", "https://x/releases/download//", "https://x", ""} {
		for _, version := range []string{"1.2.3", "v1.2.3", "vv1", ""} {
			values.Addresses = append(values.Addresses, [4]string{source, version, outpostbuild.ReleaseURL(source, version), outpostbuild.ReleasePageURL(source, version)})
		}
	}
	for _, instance := range []string{"default", "check", ""} {
		for _, path := range []string{"/home/u/.local/bin/attn", "/home/u/.local/bin/./attn", "/home/u/.local/bin/attn-check", "/home/u/check/attn", ""} {
			refusal := ""
			if err := outpostbuild.CheckInstallTarget(instance, path, "/home/u/"); err != nil {
				refusal = err.Error()
			}
			values.Targets = append(values.Targets, [4]string{instance, path, "/home/u/", refusal})
		}
	}
	for _, build := range []bridge.Build{{Version: "1", SourceFingerprint: "git:<a>&é", ProtocolVersion: "p"}, {}} {
		for _, platform := range []string{"linux/amd64", "arm64", ""} {
			values.Folders = append(values.Folders, folderOfBuild{build, platform, outpostbuild.CacheDir("/cache/", build, platform)})
		}
	}
	for _, text := range []string{"", "0", "0s", "-1s", "1.5h", "90", "2m3.25s", "x", "1ns", "1us", "1µs", "9223372036854775807ns", "9223372036854775808ns", " 1s", "+5s", ".5s", "1h1h"} {
		t.Setenv(selfupdate.BuildTimeoutEnv, text)
		t.Setenv(selfupdate.StepTimeoutEnv, text)
		values.Durations = append(values.Durations, [3]string{text, selfupdate.BuildTimeoutFromEnv().String(), selfupdate.StepTimeoutFromEnv().String()})
	}
	Matches(t, "../../rust/attn-links/testdata/values.json", values)
}

var gatewayMessages = []any{
	homegateway.HomeGatewayApprovalRule{},
	homegateway.HomeGatewayApprovalRuleRevoke{},
	homegateway.HomeGatewayApprovalRules{},
	homegateway.HomeGatewayArtifactBox{},
	homegateway.HomeGatewayArtifactChanged{},
	homegateway.HomeGatewayArtifactChunk{},
	homegateway.HomeGatewayArtifactClose{},
	homegateway.HomeGatewayArtifactComment{},
	homegateway.HomeGatewayArtifactCommentCommand{},
	homegateway.HomeGatewayArtifactCommentResult{},
	homegateway.HomeGatewayArtifactError{},
	homegateway.HomeGatewayArtifactGet{},
	homegateway.HomeGatewayArtifactOpen{},
	homegateway.HomeGatewayArtifactWindow{},
	homegateway.HomeGatewayAsk{},
	homegateway.HomeGatewayAskAnswer{},
	homegateway.HomeGatewayAskAnswerArtifact{},
	homegateway.HomeGatewayAskAnswerCommand{},
	homegateway.HomeGatewayAskAnswerResult{},
	homegateway.HomeGatewayAskChoice{},
	homegateway.HomeGatewayAskCommandBlock{},
	homegateway.HomeGatewayAskCommandOpen{},
	homegateway.HomeGatewayAskCommandOpenResult{},
	homegateway.HomeGatewayAskCommandRun{},
	homegateway.HomeGatewayAskDefault{},
	homegateway.HomeGatewayAskDismissCommand{},
	homegateway.HomeGatewayAskDismissResult{},
	homegateway.HomeGatewayAskEvent{},
	homegateway.HomeGatewayAskFile{},
	homegateway.HomeGatewayAskImage{},
	homegateway.HomeGatewayAskImageChunk{},
	homegateway.HomeGatewayAskImageError{},
	homegateway.HomeGatewayAskNumberSpec{},
	homegateway.HomeGatewayAskPart{},
	homegateway.HomeGatewayAskPlace{},
	homegateway.HomeGatewayAskQuestion{},
	homegateway.HomeGatewayAskReply{},
	homegateway.HomeGatewayAskSeedMentions{},
	homegateway.HomeGatewayAskSeedMentionsResult{},
	homegateway.HomeGatewayAskThread{},
	homegateway.HomeGatewayAskWhen{},
	homegateway.HomeGatewayAsks{},
	homegateway.HomeGatewayAttnData{},
	homegateway.HomeGatewayCardConfirm{},
	homegateway.HomeGatewayCardOpens{},
	homegateway.HomeGatewayCardScreen{},
	homegateway.HomeGatewayCardSource{},
	homegateway.HomeGatewayCardUnwatch{},
	homegateway.HomeGatewayCardWatch{},
	homegateway.HomeGatewayChatApprove{},
	homegateway.HomeGatewayChatApproveResult{},
	homegateway.HomeGatewayChatContinue{},
	homegateway.HomeGatewayChatDraft{},
	homegateway.HomeGatewayChatDraftChanged{},
	homegateway.HomeGatewayChatDraftPicture{},
	homegateway.HomeGatewayChatDraftSave{},
	homegateway.HomeGatewayChatDraftSaveResult{},
	homegateway.HomeGatewayChatDrafts{},
	homegateway.HomeGatewayChatPicture{},
	homegateway.HomeGatewayChatPictureChunk{},
	homegateway.HomeGatewayChatPictureError{},
	homegateway.HomeGatewayChatResult{},
	homegateway.HomeGatewayChatRows{},
	homegateway.HomeGatewayChatRowsResult{},
	homegateway.HomeGatewayChatStop{},
	homegateway.HomeGatewayChatStopTarget{},
	homegateway.HomeGatewayChatWatch{},
	homegateway.HomeGatewayCheckTally{},
	homegateway.HomeGatewayCourierAck{},
	homegateway.HomeGatewayCourierClose{},
	homegateway.HomeGatewayCourierEnded{},
	homegateway.HomeGatewayCrewMemberBetweenSessions{},
	homegateway.HomeGatewayCrewStart{},
	homegateway.HomeGatewayCrewStartResult{},
	homegateway.HomeGatewayDataChange{},
	homegateway.HomeGatewayDelegationRole{},
	homegateway.HomeGatewayFileChunk{},
	homegateway.HomeGatewayFileClose{},
	homegateway.HomeGatewayFileError{},
	homegateway.HomeGatewayFileOpen{},
	homegateway.HomeGatewayFileOpened{},
	homegateway.HomeGatewayFileShownBy{},
	homegateway.HomeGatewayGarden{},
	homegateway.HomeGatewayGardenSeeds{},
	homegateway.HomeGatewayHello{},
	homegateway.HomeGatewayLaunch{},
	homegateway.HomeGatewayModule{},
	homegateway.HomeGatewayModuleChanged{},
	homegateway.HomeGatewayModuleLocalData{},
	homegateway.HomeGatewayModuleResult{},
	homegateway.HomeGatewayModuleRun{},
	homegateway.HomeGatewayModuleScreen{},
	homegateway.HomeGatewayModuleSources{},
	homegateway.HomeGatewayModuleWrite{},
	homegateway.HomeGatewayPairingRevoke{},
	homegateway.HomeGatewayPairingRevokeResult{},
	homegateway.HomeGatewayPing{},
	homegateway.HomeGatewayPlotProgress{},
	homegateway.HomeGatewayPong{},
	homegateway.HomeGatewayProfile{},
	homegateway.HomeGatewayPushBell{},
	homegateway.HomeGatewayPushBellClear{},
	homegateway.HomeGatewayPushBellClearResult{},
	homegateway.HomeGatewayPushBellSet{},
	homegateway.HomeGatewayPushBellSetResult{},
	homegateway.HomeGatewayPushKey{},
	homegateway.HomeGatewayPushPrefs{},
	homegateway.HomeGatewayPushPrefsEvent{},
	homegateway.HomeGatewayPushPrefsSet{},
	homegateway.HomeGatewayPushPrefsSetResult{},
	homegateway.HomeGatewayPushRules{},
	homegateway.HomeGatewayRefused{},
	homegateway.HomeGatewaySeed{},
	homegateway.HomeGatewaySeedBlockToggle{},
	homegateway.HomeGatewaySeedBodyChunk{},
	homegateway.HomeGatewaySeedBodyGet{},
	homegateway.HomeGatewaySeedBodyMismatch{},
	homegateway.HomeGatewaySeedChanged{},
	homegateway.HomeGatewaySeedCheck{},
	homegateway.HomeGatewaySeedDetail{},
	homegateway.HomeGatewaySeedError{},
	homegateway.HomeGatewaySeedGet{},
	homegateway.HomeGatewaySeedLogEntry{},
	homegateway.HomeGatewaySeedLookup{},
	homegateway.HomeGatewaySeedLookupResult{},
	homegateway.HomeGatewaySeedMention{},
	homegateway.HomeGatewaySeedMove{},
	homegateway.HomeGatewaySeedNoteCommand{},
	homegateway.HomeGatewaySeedResult{},
	homegateway.HomeGatewaySeedWait{},
	homegateway.HomeGatewaySeedWaitEndCommand{},
	homegateway.HomeGatewaySession{},
	homegateway.HomeGatewaySessions{},
	homegateway.HomeGatewaySessionsClosed{},
	homegateway.HomeGatewaySessionsClosedResult{},
	homegateway.HomeGatewaySurfaceAction{},
	homegateway.HomeGatewaySurfaceActionResult{},
	homegateway.HomeGatewaySurfaceChanged{},
	homegateway.HomeGatewaySurfaceClose{},
	homegateway.HomeGatewaySurfaceOpen{},
	homegateway.HomeGatewayUnserved{},
	homegateway.HomeGatewayWaitCondition{},
	homegateway.HomeGatewayWaitEnd{},
	homegateway.HomeGatewayWakeCheck{},
	homegateway.HomeGatewayWelcome{},
	homegateway.SubmitPrompt{},
	homegateway.SubmitResult{},
	homegateway.TerminalAttach{},
	homegateway.TerminalCredit{},
	homegateway.TerminalDetach{},
	homegateway.TerminalEnded{},
	homegateway.TerminalError{},
	homegateway.TerminalFocus{},
	homegateway.TerminalInput{},
	homegateway.TerminalResize{},
	homegateway.TerminalResized{},
	homegateway.TerminalScreen{},
}
