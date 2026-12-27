package garden

import (
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
)

type CheckVerb string

const (
	CheckVerbAdd     CheckVerb = "add"
	CheckVerbEdit    CheckVerb = "edit"
	CheckVerbRemove  CheckVerb = "remove"
	CheckVerbRestore CheckVerb = "restore"
	CheckVerbReport  CheckVerb = "report"
	CheckVerbConfirm CheckVerb = "confirm"
	CheckVerbReject  CheckVerb = "reject"
	CheckVerbUncheck CheckVerb = "uncheck"
	CheckVerbReopen  CheckVerb = "reopen"
)

var CheckVerbs = []CheckVerb{
	CheckVerbAdd, CheckVerbEdit, CheckVerbRemove, CheckVerbRestore,
	CheckVerbReport, CheckVerbConfirm, CheckVerbReject, CheckVerbUncheck, CheckVerbReopen,
}

type CheckState string

const (
	CheckOpen      CheckState = "open"
	CheckReported  CheckState = "reported"
	CheckConfirmed CheckState = "confirmed"
	CheckRejected  CheckState = "rejected"
)

const (
	MaxChecksPerSeed     = 200
	MaxCheckTextChars    = 2000
	MaxCheckSummaryChars = 400
)

func ValidateCheckID(id string) error {
	digits, ok := strings.CutPrefix(id, "C")
	if !ok || digits == "" || strings.HasPrefix(digits, "0") {
		return protocol.Refuse(protocol.RefusalInvalidInput, "%q is not a check id: a check id is C and a number, like C1", id)
	}
	if _, err := strconv.ParseUint(digits, 10, 32); err != nil {
		return protocol.Refuse(protocol.RefusalInvalidInput, "%q is not a check id: a check id is C and a number, like C1", id)
	}
	return nil
}
