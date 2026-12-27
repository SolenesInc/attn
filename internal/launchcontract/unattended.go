package launchcontract

type UnattendedLaunchSpec struct {
	Agent               string `json:"driver"`
	Model               string `json:"model,omitempty"`
	Effort              string `json:"effort,omitempty"`
	Advisor             string `json:"advisor,omitempty"`
	Executable          string `json:"executable,omitempty"`
	ApprovalProductMode string `json:"approval_product_mode"`
	ApprovalDriverMode  string `json:"approval_driver_mode"`
	DirectoryTrust      string `json:"directory_trust"`
	Recovery            string `json:"recovery"`
}

func (s UnattendedLaunchSpec) IsZero() bool {
	return s == (UnattendedLaunchSpec{})
}
