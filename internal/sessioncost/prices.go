package sessioncost

const CodexAutoReviewAlias = "codex-auto-review"

var OpenAIBillingModels = []string{
	"gpt-6.3-astra",
	"gpt-6.2-sol",
	"gpt-6.1-terra",
	"gpt-6.1-sol",
	"gpt-6-luna",
	"gpt-6-sol",
	"gpt-6-astra",
	"gpt-5.6-luna",
	"gpt-5.6-terra",
	"gpt-5.6-sol",
	"gpt-5.5",
	"gpt-5.4-mini",
	"gpt-5.3-codex",
	"gpt-5-codex",
}

var builtInBilledAs = map[string]string{
	CodexAutoReviewAlias: "gpt-6-luna",
}

func DefaultBilledAs(alias string) string {
	return builtInBilledAs[alias]
}
