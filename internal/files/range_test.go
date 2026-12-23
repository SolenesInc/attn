package files

import "testing"

func TestARangeHeaderAsksForTheBytesRFC9110SaysItDoes(t *testing.T) {
	for _, c := range []struct {
		header       string
		size         int64
		from, length int64
		partial      bool
		refused      bool
	}{
		{header: "", size: 100, length: 100},
		{header: "bytes=0-1", size: 100, length: 2, partial: true},
		{header: "bytes=10-19", size: 100, from: 10, length: 10, partial: true},
		{header: "bytes=10-", size: 100, from: 10, length: 90, partial: true},
		{header: "bytes=99-", size: 100, from: 99, length: 1, partial: true},
		{header: "bytes=90-500", size: 100, from: 90, length: 10, partial: true},
		{header: "bytes=0-9223372036854775807", size: 100, length: 100, partial: true},
		{header: "bytes=-10", size: 100, from: 90, length: 10, partial: true},
		{header: "bytes=-500", size: 100, length: 100, partial: true},
		{header: "bytes=100-", size: 100, refused: true},
		{header: "bytes=-0", size: 100, refused: true},
		{header: "bytes=0-", size: 0, refused: true},
		{header: "bytes=-5", size: 0, refused: true},
		{header: "bytes=5-2", size: 100, length: 100},
		{header: "bytes=0-1,5-6", size: 100, length: 100},
		{header: "bytes=a-b", size: 100, length: 100},
		{header: "bytes=-", size: 100, length: 100},
		{header: "bytes=+1-2", size: 100, length: 100},
		{header: "lines=0-1", size: 100, length: 100},
	} {
		from, length, partial, err := requestedRange(c.header, c.size)
		if (err != nil) != c.refused {
			t.Errorf("%q of %d bytes: %v, want refused=%v", c.header, c.size, err, c.refused)
			continue
		}
		if !c.refused && (from != c.from || length != c.length || partial != c.partial) {
			t.Errorf("%q of %d bytes asks for %d from %d (partial %v), want %d from %d (partial %v)", c.header, c.size, length, from, partial, c.length, c.from, c.partial)
		}
	}
}
