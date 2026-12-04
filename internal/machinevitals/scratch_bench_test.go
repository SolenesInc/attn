package machinevitals

import "testing"

func BenchmarkPass(b *testing.B) {
	folders := []string{"/", "/tmp"}
	for b.Loop() {
		if _, err := readCPU(); err != nil {
			b.Fatal(err)
		}
		if _, err := readSystem(); err != nil {
			b.Fatal(err)
		}
		disks(folders)
	}
}
