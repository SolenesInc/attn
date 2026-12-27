package pty

import (
	"errors"

	"github.com/victorarias/attn/internal/ghosttyvt"
)

type KittyPlacement = ghosttyvt.KittyPlacement

type KittyImage = ghosttyvt.KittyImage

var ErrKittyImageNotFound = errors.New("kitty image not found")
