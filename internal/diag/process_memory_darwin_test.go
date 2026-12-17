//go:build darwin && cgo

package diag

import (
	"encoding/binary"
	"slices"
	"testing"
)

func procArgsBuffer(path string, padding int, args, env []string) []byte {
	raw := binary.LittleEndian.AppendUint32(nil, uint32(len(args)))
	raw = append(raw, path...)
	raw = append(raw, make([]byte, 1+padding)...)
	for _, field := range slices.Concat(args, env) {
		raw = append(append(raw, field...), 0)
	}
	return raw
}

func TestProcArgsReadsTheArgumentsTheKernelReportsAndNotTheEnvironment(t *testing.T) {
	helper := "/Applications/attn.app/Contents/Frameworks/attn-app Helper.app/Contents/MacOS/attn-app Helper"
	for _, tc := range []struct {
		name string
		raw  []byte
		want []string
	}{
		{"helper", procArgsBuffer(helper, 3, []string{helper, "--type=renderer"}, []string{"HOME=/Users/a"}), []string{helper, "--type=renderer"}},
		{"no padding", procArgsBuffer("/bin/sh", 0, []string{"sh", "-c", "true"}, nil), []string{"sh", "-c", "true"}},
		{"empty argument", procArgsBuffer("/bin/echo", 2, []string{"echo", "", "x"}, []string{"A=1"}), []string{"echo", "", "x"}},
		{"argument count past the end", procArgsBuffer("/bin/sh", 1, []string{"sh"}, nil)[:4+len("/bin/sh")+2], []string{}},
		{"no path end", append(binary.LittleEndian.AppendUint32(nil, 1), "/bin/sh"...), nil},
		{"shorter than the count", []byte{1, 0}, nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := procArgs(tc.raw); !slices.Equal(got, tc.want) {
				t.Fatalf("procArgs = %q; want %q", got, tc.want)
			}
		})
	}
}
