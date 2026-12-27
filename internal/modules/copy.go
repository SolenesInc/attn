package modules

// MaxCopyBytes bounds the files of one pull or push, which cross to the caller's machine in one
// message (protocol.MaxSocketFrameBytes, 8 MiB, carries 6 MiB as base64).
// Measured 2026-12-22: the largest module in use, messages, is 459,996 bytes in 39 files; Glance is
// 187,685 bytes and the largest built-in, sessions, 105,624.
const MaxCopyBytes = 4 << 20

func tooLarge(size, limit int64) *Refusal {
	return refused(CodeTooLarge, "the module's files hold %d bytes, more than the %d a pull or a push carries; keep a large file that a program needs in the folder {attn module files} prints", size, limit)
}
