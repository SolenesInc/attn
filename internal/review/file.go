package review

// Search limits: a name or a word common across the repository matches
// thousands of lines, and the list is for picking one, so it stops early and
// says so. A specific name matched fewer than 10 lines across attn. A hit
// shows about 80 characters, and attn's longest hit for common words was
// 8,889 bytes beside a 92 KB generated line, so a hit carries the part of its
// line around the match.
const (
	MaxSearchHits       = 500
	MaxSearchHitsInFile = 20
	MaxSearchHitBytes   = 512
)
