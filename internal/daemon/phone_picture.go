package daemon

import (
	"image"
	"image/color"
	"image/jpeg"
	"image/png"
	"io"
	"math"
	"os"
	"path/filepath"

	"github.com/victorarias/attn/internal/pausepoint"
	"golang.org/x/image/draw"
)

const (
	// phonePictureBytes: on an Android emulator behind 70 ms and 20 Mbit/s, a 2.1 MB PNG took 2.5 to 3.8 s
	// and held the app's thread for 0.5 to 1.2 s. A 16.6 MB one took 17 to 26 s, held it for 3.6 to 7.7 s,
	// added 290 MB, and crashed the app out of memory in the gallery.
	phonePictureBytes = 1 << 20
	// phonePicturePixels keeps a decoded picture at 21 MB, and is a whole 1440 by 900 point window at twice the scale. As JPEG at
	// phonePictureQuality, the 2.1 MB PNG above became 664 KiB and the 16.6 MB one 639 KiB.
	phonePicturePixels  = 2880 * 1800
	phonePictureQuality = 85

	phonePictureSuffix = ".phone.jpg"
)

func phonePicture(mediaType, original string) (string, string, error) {
	source, err := os.Open(original)
	if err != nil {
		return "", "", err
	}
	defer source.Close()
	info, err := source.Stat()
	if err != nil {
		return "", "", err
	}
	size, err := png.DecodeConfig(source)
	if err != nil {
		return "", "", err
	}
	if info.Size() <= phonePictureBytes && size.Width*size.Height <= phonePicturePixels {
		return mediaType, original, nil
	}
	smaller := original + phonePictureSuffix
	if _, err := os.Stat(smaller); err == nil || !os.IsNotExist(err) {
		return "image/jpeg", smaller, err
	}
	if _, err := source.Seek(0, io.SeekStart); err != nil {
		return "", "", err
	}
	return "image/jpeg", smaller, writePhonePicture(source, smaller)
}

func writePhonePicture(source io.Reader, smaller string) error {
	pausepoint.At(pausepoint.ChatPictureCopying)
	written, err := os.CreateTemp(filepath.Dir(smaller), filepath.Base(smaller)+".*")
	if err != nil {
		return err
	}
	defer os.Remove(written.Name())
	if err := encodePhonePicture(written, source); err != nil {
		written.Close()
		return err
	}
	if err := written.Close(); err != nil {
		return err
	}
	return os.Rename(written.Name(), smaller)
}

func encodePhonePicture(smaller io.Writer, source io.Reader) error {
	full, err := png.Decode(source)
	if err != nil {
		return err
	}
	size := full.Bounds()
	scale := min(1, math.Sqrt(phonePicturePixels/float64(size.Dx()*size.Dy())))
	shown := image.NewRGBA(image.Rect(0, 0, max(1, int(float64(size.Dx())*scale)), max(1, int(float64(size.Dy())*scale))))
	draw.Draw(shown, shown.Bounds(), image.NewUniform(color.White), image.Point{}, draw.Src)
	draw.CatmullRom.Scale(shown, shown.Bounds(), full, size, draw.Over, nil)
	return jpeg.Encode(smaller, shown, &jpeg.Options{Quality: phonePictureQuality})
}
