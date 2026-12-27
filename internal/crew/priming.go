package crew

import (
	"sort"
)

const HandoffsDirName = "handoffs"

const MaxHeldSeeds = 10

func SortHandoffNames(names []string) {
	sort.Sort(sort.Reverse(sort.StringSlice(names)))
}
