package claudesdk

func argvAwaitClaim(*Options) []string { return nil }

type ClaimSessionRequest struct{}

func (ClaimSessionRequest) Subtype() string { return "claim_session" }
