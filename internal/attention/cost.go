package attention

import "github.com/victorarias/attn/internal/protocol"

type Cost struct {
	TokensIn, TokensOut int
	USD                 *float64
	Source              protocol.ModelCallUsdSource
}

var sourceStrength = map[protocol.ModelCallUsdSource]int{
	protocol.ModelCallUsdSourceReported: 0,
	protocol.ModelCallUsdSourcePriced:   1,
	protocol.ModelCallUsdSourceUnpriced: 2,
}

func CostOf(call protocol.ModelCall) Cost {
	return Cost{TokensIn: call.TokensIn, TokensOut: call.TokensOut, USD: call.CostUsd, Source: call.UsdSource}
}

func (c Cost) used() bool {
	return c.TokensIn > 0 || c.TokensOut > 0 || c.USD != nil
}

func (c Cost) Plus(other Cost) Cost {
	switch {
	case other.Source == "" || c.Source != "" && !other.used():
		return c
	case c.Source == "" || !c.used():
		return other
	}
	sum := Cost{TokensIn: c.TokensIn + other.TokensIn, TokensOut: c.TokensOut + other.TokensOut, Source: c.Source}
	if sourceStrength[other.Source] > sourceStrength[c.Source] {
		sum.Source = other.Source
	}
	if sum.Source != protocol.ModelCallUsdSourceUnpriced {
		sum.USD = protocol.Ptr(protocol.Deref(c.USD) + protocol.Deref(other.USD))
	}
	return sum
}
