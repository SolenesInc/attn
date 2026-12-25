package enginecompare_test

import (
	"bufio"
	"encoding/json"
	"errors"
	"os"
	"os/exec"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/testworld"
)

type rustHome struct {
	t       *testing.T
	ask     *json.Encoder
	answers *bufio.Scanner
}

type homeAnswer struct {
	QR         string   `json:"qr"`
	Error      string   `json:"error"`
	PushSilent bool     `json:"push_silent"`
	OldApps    []string `json:"old_apps"`
	Codes      int      `json:"codes"`
}

// startRustHome runs the Rust end of the link. The home ends when the test does, and its exit says that it stopped cleanly.
func startRustHome(t *testing.T, cloudURL string) *rustHome {
	t.Helper()
	command := exec.Command(setting(t, "ATTN_COMPARE_CLOUDLINK_HOME"), cloudURL, t.TempDir())
	command.Stderr = os.Stderr
	requests, err := command.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	answers, err := command.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := command.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		requests.Close()
		if err := command.Wait(); err != nil {
			t.Errorf("the Rust home ended with %v", err)
		}
	})
	home := &rustHome{t: t, ask: json.NewEncoder(requests), answers: bufio.NewScanner(answers)}
	home.asked("connected", nil)
	return home
}

func (h *rustHome) asked(op string, fields map[string]any) homeAnswer {
	h.t.Helper()
	request := map[string]any{"op": op}
	for name, value := range fields {
		request[name] = value
	}
	if err := h.ask.Encode(request); err != nil {
		h.t.Fatal(err)
	}
	if !h.answers.Scan() {
		h.t.Fatalf("the Rust home ended before it answered %s", op)
	}
	var answer homeAnswer
	if err := json.Unmarshal(h.answers.Bytes(), &answer); err != nil {
		h.t.Fatalf("the Rust home answered %s: %v", h.answers.Text(), err)
	}
	return answer
}

func (h *rustHome) qr() testworld.PhoneQR {
	h.t.Helper()
	answer := h.asked("pair", nil)
	if answer.Error != "" {
		h.t.Fatalf("a pairing code: %s", answer.Error)
	}
	return testworld.ParsePhoneQR(h.t, answer.QR)
}

func paired(t *testing.T, phone *testworld.Phone, qr testworld.PhoneQR) *testworld.PhoneSocket {
	t.Helper()
	socket, err := phone.DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	socket.Hello()
	return socket
}

func resumed(t *testing.T, phone *testworld.Phone, qr testworld.PhoneQR) *testworld.PhoneSocket {
	t.Helper()
	socket, err := phone.Dial(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Resume(qr); err != nil {
		t.Fatal(err)
	}
	socket.Hello()
	return socket
}

func echoes(t *testing.T, socket *testworld.PhoneSocket, message string) {
	t.Helper()
	socket.Send(message)
	heard, err := socket.Next()
	if err != nil {
		t.Fatal(err)
	}
	var echoed string
	if err := json.Unmarshal(heard, &echoed); err != nil || echoed != message {
		t.Fatalf("a message of %d bytes came back as %d bytes (%v)", len(message), len(echoed), err)
	}
}

func TestAPhoneSpeaksWithARustHome(t *testing.T) {
	cloud := testworld.StartCloud(t)
	home := startRustHome(t, cloud.HomeURL)
	qr := home.qr()
	phone := testworld.NewPhone(t, cloud, "Phone")
	socket := paired(t, phone, qr)
	largest := strings.Repeat("x", cloudlink.MaxMessageBytes-len(`""`))
	for _, message := range []string{"hello", "", largest, "after the largest"} {
		echoes(t, socket, message)
	}

	other := testworld.NewPhone(t, cloud, "Other")
	if _, err := other.DialToPair(qr); !errors.Is(err, testworld.ErrNotAdmitted) {
		t.Fatalf("a second phone with the same code got %v", err)
	}
	otherSocket := paired(t, other, home.qr())
	echoes(t, otherSocket, "from the other")
	echoes(t, socket, "still here")

	socket.Close()
	echoes(t, resumed(t, phone, qr), "back again")

	home.asked("revoke", map[string]any{"phone": phone.PhoneID()})
	echoes(t, otherSocket, "said after the relay read who is left")
	if _, err := phone.Dial(qr); !errors.Is(err, testworld.ErrNotAdmitted) {
		t.Fatalf("a revoked phone got %v", err)
	}
}

func TestARustHomeComesBackAfterItsConnectionIsCut(t *testing.T) {
	cloud := testworld.StartCloud(t)
	cloud.SetPushSilent(false)
	home := startRustHome(t, cloud.HomeURL)
	qr := home.qr()
	phone := testworld.NewPhone(t, cloud, "Phone")
	paired(t, phone, qr).RegisterForPush()

	push := func(silent bool, text string) string {
		t.Helper()
		return home.asked("push", map[string]any{"phone": phone.PhoneID(), "silent": silent, "text": text}).Error
	}
	if refusal := push(false, `{"type":"note","title":"Ready"}`); refusal != "" {
		t.Fatal(refusal)
	}
	if note, err := phone.OpenPush(<-cloud.Pushes()); err != nil || note.Title != "Ready" {
		t.Fatalf("the phone opened %+v (%v)", note, err)
	}
	if refusal := push(true, "{}"); refusal != "the Cloud Relay does not advertise push_silent" {
		t.Fatalf("a silent push to a relay without them: %q", refusal)
	}

	cloud.SetPushSilent(true)
	cloud.Cut()
	if !home.asked("connected", nil).PushSilent {
		t.Fatal("the home did not read again what the relay carries")
	}
	if refusal := push(true, `{"type":"clear","ids":["n-1"]}`); refusal != "" {
		t.Fatal(refusal)
	}
	sent := <-cloud.Pushes()
	if clear, err := phone.OpenPushClear(sent); err != nil || !sent.Silent || !slices.Equal(clear.IDs, []string{"n-1"}) {
		t.Fatalf("the phone opened %+v (%v) from %+v", clear, err, sent)
	}
	echoes(t, resumed(t, phone, qr), "after the cut")
}

func TestARustHomeThatLeavesIsOfflineWhileItStillWorksForAPhone(t *testing.T) {
	cloud := testworld.StartCloud(t)
	home := startRustHome(t, cloud.HomeURL)
	socket := paired(t, testworld.NewPhone(t, cloud, "Phone"), home.qr())
	echoes(t, socket, "before")
	home.asked("leave", nil)
	socket.AwaitPresence(false)
	home.asked("finish", nil)
}

func TestARustHomeForgetsAPairingCodeThatNobodyWaitsFor(t *testing.T) {
	cloud := testworld.StartCloud(t)
	home := startRustHome(t, cloud.HomeURL)
	if left := home.asked("pair_without_waiting", nil).Codes; left != 0 {
		t.Fatalf("%d pairing codes are left", left)
	}
	paired(t, testworld.NewPhone(t, cloud, "Phone"), home.qr())
}

func TestARustHomeNamesAPhoneAppThatIsTooOld(t *testing.T) {
	cloud := testworld.StartCloud(t)
	home := startRustHome(t, cloud.HomeURL)
	qr := home.qr()
	phone := testworld.NewPhone(t, cloud, "Phone")
	paired(t, phone, qr).Close()

	old, err := phone.Dial(qr)
	if err != nil {
		t.Fatal(err)
	}
	old.OfferClassicalResume(qr)
	if err := old.Resume(qr); err != nil {
		t.Fatal(err)
	}
	if apps := home.asked("phones", nil).OldApps; !slices.Equal(apps, []string{phone.PhoneID()}) {
		t.Fatalf("old phone apps %v, want %s", apps, phone.PhoneID())
	}
	old.Hello()
	if apps := home.asked("phones", nil).OldApps; len(apps) != 0 {
		t.Fatalf("a phone that spoke the new handshake is still old: %v", apps)
	}
}
