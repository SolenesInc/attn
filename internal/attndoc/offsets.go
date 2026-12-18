package attndoc

import (
	"fmt"
	"unicode/utf16"
	"unicode/utf8"
)

// UTF8ToUTF16Offset converts a UTF-8 byte offset within s to a UTF-16 code-unit offset.
func UTF8ToUTF16Offset(s string, utf8ByteOffset int) (int, error) {
	if utf8ByteOffset < 0 || utf8ByteOffset > len(s) {
		return 0, fmt.Errorf("utf-8 offset %d out of range [0, %d]", utf8ByteOffset, len(s))
	}
	if utf8ByteOffset < len(s) && !utf8.RuneStart(s[utf8ByteOffset]) {
		return 0, fmt.Errorf("utf-8 offset %d is not on a rune boundary", utf8ByteOffset)
	}
	units := 0
	for _, r := range s[:utf8ByteOffset] {
		units += utf16.RuneLen(r)
	}
	return units, nil
}

// UTF16ToUTF8Offset converts a UTF-16 code-unit offset within s to a UTF-8 byte offset.
func UTF16ToUTF8Offset(s string, utf16Offset int) (int, error) {
	if utf16Offset < 0 {
		return 0, fmt.Errorf("utf-16 offset %d must be non-negative", utf16Offset)
	}
	units := 0
	for byteOff, r := range s {
		if units == utf16Offset {
			return byteOff, nil
		}
		step := utf16.RuneLen(r)
		if units+step > utf16Offset {
			return 0, fmt.Errorf("utf-16 offset %d splits surrogate pair at byte %d", utf16Offset, byteOff)
		}
		units += step
	}
	if units == utf16Offset {
		return len(s), nil
	}
	return 0, fmt.Errorf("utf-16 offset %d out of range [0, %d]", utf16Offset, units)
}
