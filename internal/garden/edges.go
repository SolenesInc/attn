package garden

const (
	EdgeBlocks         = "blocks"
	EdgePartOf         = "part-of"
	EdgeSownFrom       = "sown-from"
	EdgeDiscoveredFrom = "discovered-from"
	EdgeRelatesTo      = "relates-to"
)

var LinkableKinds = []string{EdgeBlocks, EdgePartOf, EdgeDiscoveredFrom}
