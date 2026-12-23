package sessioncost

var builtInRateCards = map[string]RateCard{
	"claude-fable-5-2": withCacheRead(anthropicRates(8, 40), 0.2),
	"claude-fable-5-1": withCacheRead(anthropicRates(10, 50), 0.25),
	"claude-fable-5":   anthropicRates(10, 50),
	// https://platform.claude.com/docs/en/about-claude/pricing (2026-12-23).
	"claude-opus-5-6":           withCacheRead(anthropicRates(4, 20), 0.2),
	"claude-sonnet-5-6":         withCacheRead(anthropicRates(2, 10), 0.1),
	"claude-opus-5-5":           withCacheRead(anthropicRates(4, 20), 0.2),
	"claude-opus-5":             anthropicRates(5, 25),
	"claude-opus-4-8":           anthropicRates(5, 25),
	"claude-opus-4-6":           anthropicRates(5, 25),
	"claude-sonnet-5-5":         withCacheRead(anthropicRates(2, 10), 0.1),
	"claude-sonnet-5":           anthropicRates(2, 10),
	"claude-sonnet-4-6":         anthropicRates(3, 15),
	"claude-haiku-4-5":          anthropicRates(1, 5),
	"claude-haiku-4-5-20251001": anthropicRates(1, 5),

	"gpt-5-codex":   openAIRates(1.25, 10, 0.125, 0),
	"gpt-5.3-codex": openAIRates(1.75, 14, 0.175, 0),
	"gpt-5.4-mini":  openAIRates(0.75, 4.5, 0.075, 0),
	"gpt-5.5":       openAIRates(5, 30, 0.5, 0),

	"gpt-5.6-sol":   openAIRates(4, 20, 0.4, 5),
	"gpt-5.6-terra": openAIRates(2, 12, 0.2, 2.5),
	"gpt-5.6-luna":  openAIRates(0.2, 1.2, 0.02, 0.25),

	"gpt-6-astra": openAIRates(10, 50, 1, 12.5),
	"gpt-6-sol":   openAIRates(2, 10, 0.2, 2.5),
	"gpt-6-luna":  openAIRates(0.1, 0.5, 0.01, 0.125),
	// https://developers.openai.com/api/docs/models/gpt-6.1-sol (2026-09-29).
	"gpt-6.1-sol": openAIRates(2, 10, 0.1, 2.5),
	// https://developers.openai.com/api/docs/models/gpt-6.1-terra (2026-12-07).
	"gpt-6.1-terra": openAIRates(1, 5, 0.05, 1.25),
	// https://developers.openai.com/api/docs/models/gpt-6.2-sol (2026-12-23).
	"gpt-6.2-sol": openAIRates(2, 10, 0.1, 2.5),
	// https://developers.openai.com/api/docs/models/gpt-6.3-astra (2026-12-23).
	"gpt-6.3-astra": openAIRates(8, 40, 0.4, 10),
}

var fastRateMultipliers = map[string]float64{
	// https://platform.claude.com/docs/en/about-claude/pricing (2026-12-23), Fast mode pricing.
	"claude-opus-5-6":  2,
	"claude-fable-5-2": 2,
	"claude-opus-5-5":  2,
	"claude-opus-5":    2,
	"claude-opus-4-8":  2,
	"claude-opus-4-6":  6,

	// https://developers.openai.com/api/docs/pricing (2026-12-23), Fast table.
	"gpt-6.3-astra": 2,
	"gpt-6.2-sol":   2,
	"gpt-6.1-sol":   2,
	"gpt-6.1-terra": 2,
	"gpt-6-astra":   2,
	"gpt-6-sol":     2,
	"gpt-6-luna":    2,
	"gpt-5.6-sol":   2,
	"gpt-5.6-terra": 2,
	"gpt-5.6-luna":  2,
	"gpt-5.5":       2.5,
	"gpt-5.4-mini":  2,
	"gpt-5.3-codex": 2,
}

func fastRates(card RateCard, multiplier float64) RateCard {
	return RateCard{
		InputUSDPerMTok:        card.InputUSDPerMTok * multiplier,
		OutputUSDPerMTok:       card.OutputUSDPerMTok * multiplier,
		CacheReadUSDPerMTok:    card.CacheReadUSDPerMTok * multiplier,
		CacheWrite5mUSDPerMTok: card.CacheWrite5mUSDPerMTok * multiplier,
		CacheWrite1hUSDPerMTok: card.CacheWrite1hUSDPerMTok * multiplier,
	}
}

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

const (
	openAILongContextPromptTokens     = 272_000
	openAILongContextInputMultiplier  = 2
	openAILongContextOutputMultiplier = 1.5
)

var openAILongContextModels = map[string]bool{
	"gpt-5.5":       true,
	"gpt-5.6-sol":   true,
	"gpt-5.6-terra": true,
	"gpt-5.6-luna":  true,
	"gpt-6-astra":   true,
	"gpt-6-sol":     true,
	"gpt-6-luna":    true,
	"gpt-6.1-sol":   true,
	"gpt-6.1-terra": true,
	"gpt-6.2-sol":   true,
	"gpt-6.3-astra": true,
}

func longContextRates(card RateCard) RateCard {
	return RateCard{
		InputUSDPerMTok:        card.InputUSDPerMTok * openAILongContextInputMultiplier,
		OutputUSDPerMTok:       card.OutputUSDPerMTok * openAILongContextOutputMultiplier,
		CacheReadUSDPerMTok:    card.CacheReadUSDPerMTok * openAILongContextInputMultiplier,
		CacheWrite5mUSDPerMTok: card.CacheWrite5mUSDPerMTok * openAILongContextInputMultiplier,
		CacheWrite1hUSDPerMTok: card.CacheWrite1hUSDPerMTok * openAILongContextInputMultiplier,
	}
}

func anthropicRates(input, output float64) RateCard {
	return RateCard{
		InputUSDPerMTok:        input,
		OutputUSDPerMTok:       output,
		CacheReadUSDPerMTok:    input * 0.1,
		CacheWrite5mUSDPerMTok: input * 1.25,
		CacheWrite1hUSDPerMTok: input * 2,
	}
}

func withCacheRead(card RateCard, cacheRead float64) RateCard {
	card.CacheReadUSDPerMTok = cacheRead
	return card
}

func openAIRates(input, output, cacheRead, cacheWrite float64) RateCard {
	return RateCard{
		InputUSDPerMTok:        input,
		OutputUSDPerMTok:       output,
		CacheReadUSDPerMTok:    cacheRead,
		CacheWrite5mUSDPerMTok: cacheWrite,
		CacheWrite1hUSDPerMTok: cacheWrite,
	}
}
