package artifactsnap

// MaxBytes refuses a version the phone cannot show: its web view shows 14 MiB and goes blank at 15 to 16 MiB on
// Android; the largest of 243 real pages is 6.5 MB, 15.2 MB only with a video inlined.
const MaxBytes = 12 << 20

// WarnBytes warns on a version that reaches a phone slowly: 90% of real pages are under 1.2 MB, and 2 MB takes 0.9 s
// to reach a phone on broadband.
const WarnBytes = 2 << 20
