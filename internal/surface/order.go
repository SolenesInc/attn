package surface

import (
	"fmt"
	"strings"
)

const digits = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"

const smallestInteger = "A00000000000000000000000000"

// Between is a position that sorts after a and before b, where an empty a is the start and an
// empty b the end. Positions are David Greenspan's fractional indexes: an integer part whose head
// letter gives its length, so a position appended at the end stays short, then a fraction.
func Between(a, b string) (string, error) {
	if a != "" && !validPosition(a) {
		return "", fmt.Errorf("position %q is not one attn made", a)
	}
	if b != "" && !validPosition(b) {
		return "", fmt.Errorf("position %q is not one attn made", b)
	}
	if a != "" && b != "" && a >= b {
		return "", fmt.Errorf("position %q does not sort before %q", a, b)
	}
	switch {
	case a == "" && b == "":
		return "a0", nil
	case a == "":
		ib := integerPart(b)
		fb := b[len(ib):]
		if ib == smallestInteger {
			return ib + midpoint("", fb), nil
		}
		if ib < b {
			return ib, nil
		}
		if res, ok := decrementInteger(ib); ok {
			return res, nil
		}
		return "", fmt.Errorf("no position before %q", b)
	case b == "":
		ia := integerPart(a)
		if i, ok := incrementInteger(ia); ok {
			return i, nil
		}
		return ia + midpoint(a[len(ia):], ""), nil
	}
	ia, ib := integerPart(a), integerPart(b)
	fa, fb := a[len(ia):], b[len(ib):]
	if ia == ib {
		return ia + midpoint(fa, fb), nil
	}
	i, ok := incrementInteger(ia)
	if !ok {
		return "", fmt.Errorf("no position after %q", a)
	}
	if i < b {
		return i, nil
	}
	return ia + midpoint(fa, ""), nil
}

// Spread is n positions in order between a and b, each as short as a balanced split allows.
func Spread(a, b string, n int) ([]string, error) {
	if n == 0 {
		return nil, nil
	}
	if n == 1 {
		p, err := Between(a, b)
		return []string{p}, err
	}
	if b == "" {
		out := make([]string, 0, n)
		at := a
		for range n {
			p, err := Between(at, "")
			if err != nil {
				return nil, err
			}
			out = append(out, p)
			at = p
		}
		return out, nil
	}
	if a == "" {
		out := make([]string, n)
		at := b
		for i := n - 1; i >= 0; i-- {
			p, err := Between("", at)
			if err != nil {
				return nil, err
			}
			out[i] = p
			at = p
		}
		return out, nil
	}
	mid := n / 2
	c, err := Between(a, b)
	if err != nil {
		return nil, err
	}
	before, err := Spread(a, c, mid)
	if err != nil {
		return nil, err
	}
	after, err := Spread(c, b, n-mid-1)
	if err != nil {
		return nil, err
	}
	return append(append(before, c), after...), nil
}

func midpoint(a, b string) string {
	if b != "" {
		n := 0
		for n < len(b) && digitAt(a, n) == b[n] {
			n++
		}
		if n > 0 {
			return b[:n] + midpoint(tail(a, n), b[n:])
		}
	}
	digitA := 0
	if a != "" {
		digitA = strings.IndexByte(digits, a[0])
	}
	digitB := len(digits)
	if b != "" {
		digitB = strings.IndexByte(digits, b[0])
	}
	if digitB-digitA > 1 {
		return string(digits[(digitA+digitB+1)/2])
	}
	if len(b) > 1 {
		return b[:1]
	}
	return string(digits[digitA]) + midpoint(tail(a, 1), "")
}

func digitAt(s string, i int) byte {
	if i < len(s) {
		return s[i]
	}
	return digits[0]
}

func tail(s string, n int) string {
	if n >= len(s) {
		return ""
	}
	return s[n:]
}

func integerLength(head byte) int {
	switch {
	case head >= 'a' && head <= 'z':
		return int(head-'a') + 2
	case head >= 'A' && head <= 'Z':
		return int('Z'-head) + 2
	}
	return 0
}

func integerPart(key string) string { return key[:integerLength(key[0])] }

func validPosition(key string) bool {
	n := integerLength(key[0])
	if n == 0 || n > len(key) || key == smallestInteger {
		return false
	}
	for i := 1; i < len(key); i++ {
		if strings.IndexByte(digits, key[i]) < 0 {
			return false
		}
	}
	return !strings.HasSuffix(key[n:], "0") || len(key) == n
}

func incrementInteger(x string) (string, bool) {
	head, digs := x[0], []byte(x[1:])
	carry := true
	for i := len(digs) - 1; carry && i >= 0; i-- {
		d := strings.IndexByte(digits, digs[i]) + 1
		if d == len(digits) {
			digs[i] = digits[0]
		} else {
			digs[i] = digits[d]
			carry = false
		}
	}
	if !carry {
		return string(head) + string(digs), true
	}
	switch head {
	case 'Z':
		return "a" + string(digits[0]), true
	case 'z':
		return "", false
	}
	h := head + 1
	if h > 'a' {
		digs = append(digs, digits[0])
	} else {
		digs = digs[:len(digs)-1]
	}
	return string(h) + string(digs), true
}

func decrementInteger(x string) (string, bool) {
	head, digs := x[0], []byte(x[1:])
	borrow := true
	for i := len(digs) - 1; borrow && i >= 0; i-- {
		d := strings.IndexByte(digits, digs[i]) - 1
		if d == -1 {
			digs[i] = digits[len(digits)-1]
		} else {
			digs[i] = digits[d]
			borrow = false
		}
	}
	if !borrow {
		return string(head) + string(digs), true
	}
	switch head {
	case 'a':
		return "Z" + string(digits[len(digits)-1]), true
	case 'A':
		return "", false
	}
	h := head - 1
	if h < 'Z' {
		digs = append(digs, digits[len(digits)-1])
	} else {
		digs = digs[:len(digs)-1]
	}
	return string(h) + string(digs), true
}
