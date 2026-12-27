package catalog

import (
	"maps"
	"slices"
	"strings"
)

type Receipt map[string]Receipt

func ReceiptOf(paths []string) Receipt {
	root := Receipt{}
	for _, path := range paths {
		node := root
		for name := range strings.SplitSeq(path, ".") {
			if node[name] == nil {
				node[name] = Receipt{}
			}
			node = node[name]
		}
	}
	return root
}

func (r Receipt) Names() []string { return slices.Sorted(maps.Keys(r)) }

func (r Receipt) Whole() bool { return len(r) == 0 }
