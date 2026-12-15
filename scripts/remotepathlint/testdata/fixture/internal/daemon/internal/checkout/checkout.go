package checkout

import "example.com/fixture/internal/protocol"

type Verdict struct{ inspection protocol.CheckoutInspection }

func Decide(inspection protocol.CheckoutInspection, err error) Verdict {
	return Verdict{inspection: inspection}
}

func (v Verdict) Missing() bool { return !v.inspection.Exists }

type Ready struct{ directory string }

func (d Ready) Path() (string, error) { return d.directory, nil }
