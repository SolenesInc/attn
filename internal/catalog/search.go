package catalog

import (
	"cmp"
	"math"
	"slices"
	"sort"
	"strings"
	"unicode"
)

const (
	DefaultSearchLimit = 10
	MaxSearchLimit     = 25

	weightName        = 3.0
	weightFamily      = 2.0
	weightDescription = 1.0
	weightArgs        = 0.3

	bm25K1       = 1.2
	bm25B        = 0.75
	brevityBoost = 0.5
	prefixWeight = 0.3
	minPrefixLen = 4
)

type SearchArg struct {
	Name     string   `json:"name"`
	Type     string   `json:"type,omitempty"`
	Required bool     `json:"required,omitempty"`
	Values   []string `json:"values,omitempty"`
	Doc      string   `json:"doc,omitempty"`
}

type SearchDoc struct {
	Name        string
	Family      string
	Effect      Effect
	Signature   string
	Summary     string
	Description string
	Args        []SearchArg
}

type SearchOptions struct {
	Query  string `json:"query,omitempty"`
	Family string `json:"family,omitempty"`
	Limit  int    `json:"limit,omitempty"`
	Offset int    `json:"offset,omitempty"`
}

type SearchHit struct {
	Name      string      `json:"name"`
	Family    string      `json:"family"`
	Effect    Effect      `json:"effect"`
	Signature string      `json:"signature"`
	Summary   string      `json:"summary"`
	Args      []SearchArg `json:"args,omitempty"`
	Note      string      `json:"note,omitempty"`
}

type SearchNext struct {
	Offset int `json:"offset"`
}

type SearchResult struct {
	Items     []SearchHit `json:"items"`
	Total     int         `json:"total"`
	Remaining int         `json:"remaining"`
	Next      *SearchNext `json:"next"`
}

type searchField int

const (
	fieldName searchField = iota
	fieldFamily
	fieldDescription
	fieldArgs
	fieldCount
)

var fieldWeights = [fieldCount]float64{
	fieldName:        weightName,
	fieldFamily:      weightFamily,
	fieldDescription: weightDescription,
	fieldArgs:        weightArgs,
}

type posting struct {
	doc    int
	weight float64
}

type indexedDoc struct {
	doc        SearchDoc
	familyKey  string
	nameKey    string
	localKey   string
	nameLength int
}

type SearchIndex struct {
	docs     []indexedDoc
	postings map[string][]posting
	words    []string
	byName   map[string]int
	byLocal  map[string][]int
}

func NewSearchIndex(docs []SearchDoc) *SearchIndex {
	indexed := make([]indexedDoc, len(docs))
	for i, doc := range docs {
		indexed[i] = makeIndexedDoc(doc)
	}
	return buildSearchIndex(indexed)
}

func NearestNames(query string, names []string, limit int) []string {
	if limit <= 0 || len(names) == 0 {
		return nil
	}
	docs := make([]indexedDoc, len(names))
	for i, name := range names {
		family := ""
		if head, _, hasSub := strings.Cut(name, "_"); hasSub {
			family = head
		}
		docs[i] = makeIndexedDoc(SearchDoc{Name: name, Family: family})
	}
	idx := buildSearchIndex(docs)
	ranked := idx.rank(query, "", false)
	if len(ranked) == 0 {
		return nil
	}
	queryKey := normalizeKey(query)
	slices.SortStableFunc(ranked, func(a, b scoredDoc) int {
		if a.exact != b.exact {
			return b.exact - a.exact
		}
		if a.score != b.score {
			return cmp.Compare(b.score, a.score)
		}
		pa := commonPrefixLen(queryKey, idx.docs[a.pos].nameKey)
		pb := commonPrefixLen(queryKey, idx.docs[b.pos].nameKey)
		if pa != pb {
			return pb - pa
		}
		return a.pos - b.pos
	})
	count := min(len(ranked), limit)
	out := make([]string, count)
	for i := range count {
		out[i] = idx.docs[ranked[i].pos].doc.Name
	}
	return out
}

func makeIndexedDoc(doc SearchDoc) indexedDoc {
	familyKey := normalizeKey(doc.Family)
	nameKey := normalizeKey(doc.Name)
	local := localCommandName(doc.Name, familyKey)
	return indexedDoc{
		doc:        doc,
		familyKey:  familyKey,
		nameKey:    nameKey,
		localKey:   normalizeKey(local),
		nameLength: max(1, len(splitWords(local))),
	}
}

func localCommandName(name, familyKey string) string {
	if familyKey != "" {
		prefix := familyKey + "_"
		if len(name) > len(prefix) && strings.HasPrefix(strings.ToLower(name), prefix) {
			return name[len(prefix):]
		}
	}
	return name
}

func buildSearchIndex(docs []indexedDoc) *SearchIndex {
	n := len(docs)
	docTokens := make([][fieldCount][]string, n)
	var totals [fieldCount]int
	byName := make(map[string]int, n)
	byLocal := make(map[string][]int, n)

	for i, entry := range docs {
		if entry.nameKey != "" {
			if _, exists := byName[entry.nameKey]; !exists {
				byName[entry.nameKey] = i
			}
		}
		if entry.localKey != "" {
			byLocal[entry.localKey] = append(byLocal[entry.localKey], i)
		}
		local := localCommandName(entry.doc.Name, entry.familyKey)
		docTokens[i][fieldName] = searchWords(local)
		if entry.familyKey != "" && entry.familyKey != entry.nameKey {
			docTokens[i][fieldFamily] = searchWords(entry.doc.Family)
		}
		var desc []string
		if entry.doc.Summary != "" {
			desc = append(desc, searchWords(entry.doc.Summary)...)
		}
		if entry.doc.Description != "" {
			desc = append(desc, searchWords(entry.doc.Description)...)
		}
		docTokens[i][fieldDescription] = desc
		var argWords []string
		for _, a := range entry.doc.Args {
			argWords = append(argWords, searchWords(a.Name)...)
			if a.Doc != "" {
				argWords = append(argWords, searchWords(a.Doc)...)
			}
		}
		docTokens[i][fieldArgs] = argWords
		for f := range fieldCount {
			totals[f] += len(docTokens[i][f])
		}
	}

	var avgLen [fieldCount]float64
	for f := range fieldCount {
		if n > 0 && totals[f] > 0 {
			avgLen[f] = float64(totals[f]) / float64(n)
		} else {
			avgLen[f] = 1
		}
	}

	postings := map[string][]posting{}
	weights := map[string]float64{}
	for i := range n {
		clear(weights)
		for f := range fieldCount {
			tokens := docTokens[i][f]
			if len(tokens) == 0 {
				continue
			}
			norm := 1 - bm25B + bm25B*float64(len(tokens))/avgLen[f]
			w := fieldWeights[f] / norm
			for _, tok := range tokens {
				weights[tok] += w
			}
		}
		for word, w := range weights {
			postings[word] = append(postings[word], posting{doc: i, weight: w})
		}
	}

	words := make([]string, 0, len(postings))
	for word := range postings {
		words = append(words, word)
	}
	sort.Strings(words)

	return &SearchIndex{
		docs:     docs,
		postings: postings,
		words:    words,
		byName:   byName,
		byLocal:  byLocal,
	}
}

type scoredDoc struct {
	pos   int
	score float64
	exact int
}

func (idx *SearchIndex) Search(opts SearchOptions) SearchResult {
	limit := opts.Limit
	if limit <= 0 {
		limit = DefaultSearchLimit
	}
	if limit > MaxSearchLimit {
		limit = MaxSearchLimit
	}
	offset := max(0, opts.Offset)

	familyKey := normalizeKey(opts.Family)
	ranked := idx.rank(opts.Query, familyKey, true)
	total := len(ranked)
	if offset >= total {
		return SearchResult{Items: []SearchHit{}, Total: total}
	}
	end := min(offset+limit, total)
	page := ranked[offset:end]
	items := make([]SearchHit, len(page))
	for i, hit := range page {
		items[i] = idx.hitFor(hit.pos)
	}
	remaining := total - offset - len(items)
	var next *SearchNext
	if remaining > 0 {
		next = &SearchNext{Offset: offset + len(items)}
	}
	return SearchResult{
		Items:     items,
		Total:     total,
		Remaining: remaining,
		Next:      next,
	}
}

func (idx *SearchIndex) hitFor(pos int) SearchHit {
	doc := idx.docs[pos].doc
	return SearchHit{
		Name:      doc.Name,
		Family:    doc.Family,
		Effect:    doc.Effect,
		Signature: doc.Signature,
		Summary:   doc.Summary,
		Args:      doc.Args,
	}
}

func (idx *SearchIndex) inScope(pos int, familyKey string) bool {
	if familyKey == "" {
		return true
	}
	entry := idx.docs[pos]
	return entry.familyKey == familyKey || entry.nameKey == familyKey || strings.HasPrefix(entry.nameKey, familyKey+"_")
}

func (idx *SearchIndex) rank(query, familyKey string, browseOnEmpty bool) []scoredDoc {
	terms := uniqueTerms(searchWords(query))
	if len(terms) == 0 {
		if !browseOnEmpty {
			return nil
		}
		var out []scoredDoc
		for i := range idx.docs {
			if idx.inScope(i, familyKey) {
				out = append(out, scoredDoc{pos: i})
			}
		}
		slices.SortFunc(out, func(a, b scoredDoc) int {
			return cmp.Compare(idx.docs[a.pos].doc.Name, idx.docs[b.pos].doc.Name)
		})
		return out
	}

	n := len(idx.docs)
	scores := make([]float64, n)
	matched := make([]int, 0, 16)
	seen := make([]bool, n)
	best := make([]float64, n)
	termMatched := make([]int, 0, 16)

	for _, term := range terms {
		termMatched = termMatched[:0]
		idx.scoreWord(term, 1.0, familyKey, best, &termMatched)
		if len(term) >= minPrefixLen {
			for _, word := range idx.prefixMatches(term) {
				idx.scoreWord(word, prefixWeight, familyKey, best, &termMatched)
			}
		}
		for _, pos := range termMatched {
			if !seen[pos] {
				seen[pos] = true
				matched = append(matched, pos)
			}
			scores[pos] += best[pos]
			best[pos] = 0
		}
	}

	exactTier := make([]int, n)
	if key := normalizeKey(query); key != "" {
		for _, pos := range idx.byLocal[key] {
			if !idx.inScope(pos, familyKey) {
				continue
			}
			exactTier[pos] = 1
			if !seen[pos] {
				seen[pos] = true
				matched = append(matched, pos)
			}
		}
		if pos, ok := idx.byName[key]; ok && idx.inScope(pos, familyKey) {
			exactTier[pos] = 2
			if !seen[pos] {
				seen[pos] = true
				matched = append(matched, pos)
			}
		}
	}

	out := make([]scoredDoc, len(matched))
	for i, pos := range matched {
		final := scores[pos] * (1 + brevityBoost/float64(idx.docs[pos].nameLength))
		out[i] = scoredDoc{pos: pos, score: final, exact: exactTier[pos]}
	}
	slices.SortFunc(out, func(a, b scoredDoc) int {
		if a.exact != b.exact {
			return b.exact - a.exact
		}
		if a.score != b.score {
			return cmp.Compare(b.score, a.score)
		}
		return cmp.Compare(idx.docs[a.pos].doc.Name, idx.docs[b.pos].doc.Name)
	})
	return out
}

func (idx *SearchIndex) scoreWord(word string, factor float64, familyKey string, best []float64, touched *[]int) {
	list := idx.postings[word]
	if len(list) == 0 {
		return
	}
	df := float64(len(list))
	idf := math.Log(1 + (float64(len(idx.docs))-df+0.5)/(df+0.5))
	for _, p := range list {
		if !idx.inScope(p.doc, familyKey) {
			continue
		}
		s := (factor * idf * p.weight * (bm25K1 + 1)) / (p.weight + bm25K1)
		if s > best[p.doc] {
			if best[p.doc] == 0 {
				*touched = append(*touched, p.doc)
			}
			best[p.doc] = s
		}
	}
}

func (idx *SearchIndex) prefixMatches(term string) []string {
	start := sort.SearchStrings(idx.words, term)
	var matches []string
	for i := start; i < len(idx.words) && strings.HasPrefix(idx.words[i], term); i++ {
		if idx.words[i] != term {
			matches = append(matches, idx.words[i])
		}
	}
	return matches
}

func normalizeKey(text string) string {
	fields := strings.FieldsFunc(strings.ToLower(strings.TrimSpace(text)), func(r rune) bool {
		return r == ' ' || r == '_' || r == '-' || r == '\t'
	})
	return strings.Join(fields, "_")
}

func commonPrefixLen(a, b string) int {
	n := 0
	for n < min(len(a), len(b)) && a[n] == b[n] {
		n++
	}
	return n
}

func uniqueTerms(terms []string) []string {
	if len(terms) <= 1 {
		return terms
	}
	seen := make(map[string]struct{}, len(terms))
	out := terms[:0]
	for _, term := range terms {
		if _, ok := seen[term]; ok {
			continue
		}
		seen[term] = struct{}{}
		out = append(out, term)
	}
	return out
}

func searchWords(text string) []string {
	parts, wholes := tokenize(text)
	if len(parts) == 0 {
		return nil
	}
	out := make([]string, 0, len(parts)+len(wholes))
	for _, w := range parts {
		out = append(out, stemPlural(w))
	}
	for _, w := range wholes {
		out = append(out, stemPlural(w))
	}
	return out
}

func splitWords(text string) []string {
	parts, _ := tokenize(text)
	return parts
}

func tokenize(text string) (parts []string, camelWholes []string) {
	runes := []rune(text)
	n := len(runes)
	for i := 0; i < n; {
		for i < n && !isASCIIAlnum(runes[i]) {
			i++
		}
		if i >= n {
			break
		}
		runStart := i
		for i < n && isASCIIAlnum(runes[i]) {
			i++
		}
		run := runes[runStart:i]
		hasCaseSplit := false
		segStart := 0
		for j := 1; j < len(run); j++ {
			prev, curr := run[j-1], run[j]
			lowerToUpper := (isASCIILower(prev) || isASCIIDigit(prev)) && isASCIIUpper(curr)
			acronymToWord := isASCIIUpper(prev) && isASCIIUpper(curr) && j+1 < len(run) && isASCIILower(run[j+1])
			if lowerToUpper || acronymToWord {
				parts = append(parts, lowerRunes(run[segStart:j]))
				segStart = j
				hasCaseSplit = true
			}
		}
		parts = append(parts, lowerRunes(run[segStart:]))
		if hasCaseSplit {
			camelWholes = append(camelWholes, lowerRunes(run))
		}
	}
	return parts, camelWholes
}

func stemPlural(word string) string {
	n := len(word)
	if n > 4 && strings.HasSuffix(word, "ies") {
		return word[:n-3] + "y"
	}
	if n > 4 && (strings.HasSuffix(word, "sses") || strings.HasSuffix(word, "shes") || strings.HasSuffix(word, "ches") || strings.HasSuffix(word, "xes") || strings.HasSuffix(word, "zes") || strings.HasSuffix(word, "uses")) {
		return word[:n-2]
	}
	if n > 2 && strings.HasSuffix(word, "s") && !strings.HasSuffix(word, "ss") && !strings.HasSuffix(word, "us") && !strings.HasSuffix(word, "is") {
		return word[:n-1]
	}
	return word
}

func isASCIIAlnum(r rune) bool { return isASCIILower(r) || isASCIIUpper(r) || isASCIIDigit(r) }
func isASCIILower(r rune) bool { return r >= 'a' && r <= 'z' }
func isASCIIUpper(r rune) bool { return r >= 'A' && r <= 'Z' }
func isASCIIDigit(r rune) bool { return r >= '0' && r <= '9' }

func lowerRunes(runes []rune) string {
	var b strings.Builder
	b.Grow(len(runes))
	for _, r := range runes {
		b.WriteRune(unicode.ToLower(r))
	}
	return b.String()
}
