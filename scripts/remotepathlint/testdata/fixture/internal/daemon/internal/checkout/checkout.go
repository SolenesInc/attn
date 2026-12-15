package checkout

import "example.com/fixture/internal/protocol"

type Verdict struct{ inspection protocol.CheckoutInspection }

func Decide(inspection protocol.CheckoutInspection, err error) Verdict {
	return Verdict{inspection: inspection}
}

func (v Verdict) Missing() bool { return !v.inspection.Exists }

type Ready struct{ directory string }

func (d Ready) Path() (string, error) { return d.directory, nil }

type Admission struct{ directory string }

func AdmitRecorded(subject, machine, directory string) (Admission, error) {
	return Admission{directory: directory}, nil
}

func ChatDirectory(cwd string) Ready { return Ready{directory: cwd} }
