package garden

import (
	"strings"

	"github.com/victorarias/attn/internal/shortid"
)

const (
	Namespace            = "core/garden"
	CollectionSeeds      = "seeds"
	CollectionSeedBodies = "seed_bodies"
	CollectionDispatches = "dispatches"
	CollectionReviewRuns = "review-runs"
)

const (
	StatusPlanted   = "planted"
	StatusGrowing   = "growing"
	StatusHarvested = "harvested"
	StatusWithered  = "withered"
	StatusParked    = "parked"
)

const (
	idPrefix = "s-"
)

func NewID() (string, error) { return shortid.New(idPrefix) }

const (
	MaxTitleChars = 400
	MaxBodyBytes  = 1 << 20
	MaxSlugChars  = 100
	MaxSlugWords  = 6
)

func StepSlug(title string) string {
	words := slugWords(title)
	kept := words[:0:0]
	for _, w := range words {
		if !slugStopWords[w] {
			kept = append(kept, w)
		}
	}
	if len(kept) == 0 {
		kept = words
	}
	if len(kept) > MaxSlugWords {
		kept = kept[:MaxSlugWords]
	}
	slug := strings.Join(kept, "-")
	if runes := []rune(slug); len(runes) > MaxSlugChars {
		slug = strings.Trim(string(runes[:MaxSlugChars]), "-")
	}
	if slug == "" {
		return "seed"
	}
	return slug
}

var slugStopWords = map[string]bool{
	"a": true, "an": true, "the": true, "of": true, "in": true, "on": true, "at": true,
	"to": true, "for": true, "with": true, "by": true, "from": true, "and": true, "or": true,
	"as": true, "is": true, "into": true, "its": true, "it": true,
}

func slugWords(title string) []string {
	var words []string
	var b strings.Builder
	flush := func() {
		if b.Len() > 0 {
			words = append(words, b.String())
			b.Reset()
		}
	}
	for _, r := range strings.ToLower(strings.TrimSpace(title)) {
		if (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') {
			b.WriteRune(r)
		} else {
			flush()
		}
	}
	flush()
	return words
}
