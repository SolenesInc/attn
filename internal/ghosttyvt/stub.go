//go:build !cgo || !((darwin && arm64) || (linux && amd64) || (linux && arm64))

package ghosttyvt

type Options struct {
	ScrollbackBytes int

	KittyImageStorageLimit uint64
}

type KittyImageFormat uint8

type KittyPlacement struct {
	ImageID         uint32
	PlacementID     uint32
	Virtual         bool
	Z               int32
	PixelWidth      uint32
	PixelHeight     uint32
	GridCols        uint32
	GridRows        uint32
	ViewportCol     int32
	ViewportRow     int32
	ViewportVisible bool
	SourceX         uint32
	SourceY         uint32
	SourceWidth     uint32
	SourceHeight    uint32
	ImageGeneration uint64
}

type KittyImage struct {
	ID         uint32
	Width      uint32
	Height     uint32
	Format     KittyImageFormat
	Generation uint64
	Data       []byte
}
