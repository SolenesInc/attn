package crew

import (
	"bytes"
	"encoding/xml"
	"errors"
	"fmt"
	"image"
	"image/png"
	"io"
	"slices"
	"strings"
	"unicode"

	"github.com/srwiley/oksvg"
	"github.com/srwiley/rasterx"
)

// MaxIconSVGBytes caps a member's SVG: an agent's drawn icon measures a few kilobytes, and the
// roster carries the SVG to every app on each crew change.
const MaxIconSVGBytes = 32 << 10

// IconPNGSide is the side in pixels of the PNG a phone draws: its 15 point mark at 3x.
const IconPNGSide = 48

const svgNamespace = "http://www.w3.org/2000/svg"

var svgElements = []string{
	"svg", "g", "defs", "symbol", "use", "title", "desc",
	"path", "circle", "ellipse", "rect", "line", "polyline", "polygon",
	"linearGradient", "radialGradient", "stop", "clipPath", "mask",
}

var svgStyleProperties = []string{
	"fill", "fill-opacity", "fill-rule", "clip-rule", "opacity",
	"stroke", "stroke-width", "stroke-opacity", "stroke-linecap", "stroke-linejoin",
	"stroke-miterlimit", "stroke-dasharray", "stroke-dashoffset",
	"stop-color", "stop-opacity", "clip-path", "mask",
}

var svgPaintProperties = []string{"color", "fill", "stroke", "stop-color"}

var svgAttributes = slices.Concat(svgStyleProperties, []string{
	"id", "viewBox", "width", "height", "preserveAspectRatio", "transform",
	"d", "cx", "cy", "r", "rx", "ry", "x", "y", "x1", "y1", "x2", "y2", "fx", "fy", "points",
	"offset", "gradientUnits", "gradientTransform", "spreadMethod",
	"clipPathUnits", "maskUnits", "maskContentUnits",
	"href",
})

// IconSVG is a member's own drawing: the SVG kept after sanitizing, and the PNG a phone draws.
type IconSVG struct {
	SVG string
	PNG []byte
}

// ParseIconSVG keeps the parts of raw that draw a picture and nothing that runs or reaches
// outside it, and rasterizes the result for the phone.
func ParseIconSVG(raw string) (IconSVG, error) {
	if len(raw) > MaxIconSVGBytes {
		return IconSVG{}, fmt.Errorf("the SVG is %d bytes; an icon is at most %d", len(raw), MaxIconSVGBytes)
	}
	clean, err := sanitizeSVG(raw)
	if err != nil {
		return IconSVG{}, fmt.Errorf("the SVG is not an icon: %w", err)
	}
	picture, err := rasterizeSVG(clean)
	if err != nil {
		return IconSVG{}, fmt.Errorf("attn cannot draw this SVG: %w", err)
	}
	return IconSVG{SVG: clean, PNG: picture}, nil
}

func sanitizeSVG(raw string) (string, error) {
	decoder := xml.NewDecoder(strings.NewReader(raw))
	decoder.Strict = true
	var out strings.Builder
	depth, skipping, seenRoot := 0, 0, false
	var keepText []bool
	for {
		token, err := decoder.Token()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			return "", err
		}
		switch t := token.(type) {
		case xml.StartElement:
			depth++
			if skipping > 0 {
				skipping++
				continue
			}
			if depth == 1 {
				if t.Name.Local != "svg" || seenRoot {
					return "", errors.New("its root element is not <svg>")
				}
				seenRoot = true
				if !slices.ContainsFunc(t.Attr, func(a xml.Attr) bool { return a.Name.Space == "" && a.Name.Local == "viewBox" }) {
					return "", errors.New("<svg> needs a viewBox")
				}
			}
			if (t.Name.Space != "" && t.Name.Space != svgNamespace) || !slices.Contains(svgElements, t.Name.Local) {
				skipping = 1
				continue
			}
			out.WriteString("<" + t.Name.Local)
			if depth == 1 {
				out.WriteString(` xmlns="` + svgNamespace + `"`)
			}
			for _, attr := range keptAttributes(t.Attr) {
				out.WriteString(" " + attr.Name.Local + `="`)
				xml.EscapeText(&out, []byte(attr.Value))
				out.WriteString(`"`)
			}
			out.WriteString(">")
			keepText = append(keepText, t.Name.Local == "title" || t.Name.Local == "desc")
		case xml.EndElement:
			depth--
			if skipping > 0 {
				skipping--
				continue
			}
			out.WriteString("</" + t.Name.Local + ">")
			keepText = keepText[:len(keepText)-1]
		case xml.CharData:
			if skipping == 0 && len(keepText) > 0 && keepText[len(keepText)-1] {
				xml.EscapeText(&out, t)
			}
		}
	}
	if !seenRoot {
		return "", errors.New("it holds no <svg> element")
	}
	return out.String(), nil
}

func keptAttributes(attrs []xml.Attr) []xml.Attr {
	var kept []xml.Attr
	keep := func(attr xml.Attr) {
		value, ok := keptAttribute(attr)
		if !ok {
			return
		}
		named := xml.Attr{Name: xml.Name{Local: attr.Name.Local}, Value: value}
		if i := slices.IndexFunc(kept, func(a xml.Attr) bool { return a.Name == named.Name }); i >= 0 {
			kept[i] = named
			return
		}
		kept = append(kept, named)
	}
	for _, attr := range attrs {
		keep(attr)
	}
	for _, attr := range attrs {
		if attr.Name.Space != "" || attr.Name.Local != "style" {
			continue
		}
		for declaration := range strings.SplitSeq(attr.Value, ";") {
			property, value, _ := strings.Cut(declaration, ":")
			property = strings.ToLower(strings.TrimSpace(property))
			value, _, _ = strings.Cut(value, "!")
			value = strings.TrimSpace(value)
			if slices.Contains(svgStyleProperties, property) && rendererReads(property, value) {
				keep(xml.Attr{Name: xml.Name{Local: property}, Value: value})
			}
		}
	}
	return kept
}

func rendererReads(property, value string) bool {
	if value == "" {
		return false
	}
	if !slices.Contains(svgPaintProperties, property) || strings.EqualFold(value, "currentColor") || strings.HasPrefix(value, "url(") {
		return true
	}
	if strings.EqualFold(value, "transparent") {
		return property == "fill" || property == "stroke"
	}
	_, err := oksvg.ParseSVGColor(value)
	return err == nil
}

func keptAttribute(attr xml.Attr) (string, bool) {
	name, value := attr.Name, strings.TrimSpace(attr.Value)
	if name.Space == "xmlns" || (name.Space == "" && name.Local == "xmlns") {
		return "", false
	}
	if name.Local == "href" {
		return value, strings.HasPrefix(value, "#") && (name.Space == "" || name.Space == "http://www.w3.org/1999/xlink" || name.Space == "xlink")
	}
	if name.Space != "" || !slices.Contains(svgAttributes, name.Local) {
		return "", false
	}
	if strings.Contains(strings.ToLower(value), "url(") && !localURL(value) {
		return "", false
	}
	if (name.Local == "fill" || name.Local == "stroke") && strings.EqualFold(value, "transparent") {
		return "none", true
	}
	return value, true
}

func localURL(value string) bool {
	inner, ok := strings.CutPrefix(value, "url(")
	if !ok {
		return false
	}
	inner, ok = strings.CutSuffix(inner, ")")
	id, local := strings.CutPrefix(strings.TrimSpace(inner), "#")
	return ok && local && id != "" && !strings.ContainsFunc(id, func(r rune) bool {
		return !(r == '-' || r == '_' || r == '.' || r == ':' || unicode.IsLetter(r) || unicode.IsDigit(r))
	})
}

func rasterizeSVG(svg string) (encodedPNG []byte, err error) {
	defer func() {
		if crash := recover(); crash != nil {
			encodedPNG, err = nil, fmt.Errorf("the renderer crashed on it (%v); simplify it, for instance by pointing each <use> at a shape that is not nested inside a group in <defs>", crash)
		}
	}()
	icon, err := oksvg.ReadIconStream(strings.NewReader(svg), oksvg.IgnoreErrorMode)
	if err != nil {
		return nil, err
	}
	w, h := icon.ViewBox.W, icon.ViewBox.H
	if w <= 0 || h <= 0 {
		return nil, errors.New("its viewBox has no area")
	}
	scale := min(IconPNGSide/w, IconPNGSide/h)
	icon.SetTarget((IconPNGSide-w*scale)/2, (IconPNGSide-h*scale)/2, w*scale, h*scale)
	picture := image.NewRGBA(image.Rect(0, 0, IconPNGSide, IconPNGSide))
	scanner := rasterx.NewScannerGV(IconPNGSide, IconPNGSide, picture, picture.Bounds())
	icon.Draw(rasterx.NewDasher(IconPNGSide, IconPNGSide, scanner), 1)
	var encoded bytes.Buffer
	if err := (&png.Encoder{CompressionLevel: png.BestCompression}).Encode(&encoded, picture); err != nil {
		return nil, err
	}
	return encoded.Bytes(), nil
}
