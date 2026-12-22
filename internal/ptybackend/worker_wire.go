package ptybackend

import (
	"encoding/base64"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/ghosttyvt"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptyworker"
	"github.com/victorarias/attn/internal/stepclock"
)

func placementsFromWire(placements []ptyworker.KittyPlacement) []pty.KittyPlacement {
	if len(placements) == 0 {
		return nil
	}
	out := make([]pty.KittyPlacement, len(placements))
	for i, p := range placements {
		out[i] = pty.KittyPlacement{
			ImageID:         p.ImageID,
			PlacementID:     p.PlacementID,
			Virtual:         p.Virtual,
			Z:               p.Z,
			PixelWidth:      p.PixelWidth,
			PixelHeight:     p.PixelHeight,
			GridCols:        p.GridCols,
			GridRows:        p.GridRows,
			ViewportCol:     p.ViewportCol,
			ViewportRow:     p.ViewportRow,
			ViewportVisible: p.ViewportVisible,
			SourceX:         p.SourceX,
			SourceY:         p.SourceY,
			SourceWidth:     p.SourceWidth,
			SourceHeight:    p.SourceHeight,
			ImageGeneration: p.ImageGeneration,
		}
	}
	return out
}

const (
	kittyFormatRGB       = "rgb"
	kittyFormatRGBA      = "rgba"
	kittyFormatGrayAlpha = "gray_alpha"
	kittyFormatGray      = "gray"
)

func decodeKittyImage(r ptyworker.KittyImageResult) (pty.KittyImage, error) {
	var format ghosttyvt.KittyImageFormat
	switch r.Format {
	case kittyFormatRGB:
		format = ghosttyvt.KittyImageRGB
	case kittyFormatRGBA:
		format = ghosttyvt.KittyImageRGBA
	case kittyFormatGrayAlpha:
		format = ghosttyvt.KittyImageGrayAlpha
	case kittyFormatGray:
		format = ghosttyvt.KittyImageGray
	default:
		return pty.KittyImage{}, fmt.Errorf("kitty image %d has unknown pixel format %q", r.ImageID, r.Format)
	}
	data, err := base64.StdEncoding.DecodeString(r.Data)
	if err != nil {
		return pty.KittyImage{}, fmt.Errorf("decode kitty image %d pixels: %w", r.ImageID, err)
	}
	return pty.KittyImage{
		ID:         r.ImageID,
		Width:      r.Width,
		Height:     r.Height,
		Format:     format,
		Generation: r.Generation,
		Data:       data,
	}, nil
}

func observationFromEvent(evt ptyworker.EventEnvelope, claim string, fallbackAt time.Time) pty.Observation {
	obs := pty.Observation{
		Source: pty.SourceUnknown,
		Claim:  claim,
		At:     fallbackAt,
	}
	if evt.StateSource != nil && *evt.StateSource != "" {
		obs.Source = pty.Source(*evt.StateSource)
	}
	if evt.StateDetail != nil {
		obs.Detail = *evt.StateDetail
	}
	if evt.StateObservedAt != nil {
		if at, err := time.Parse(time.RFC3339Nano, *evt.StateObservedAt); err == nil && !at.IsZero() {
			obs.At = stepclock.Process().WallAt(at)
		}
	}
	return obs
}
