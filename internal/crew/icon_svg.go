package crew

import (
	"bytes"
	"encoding/xml"
	"errors"
	"fmt"
	"image"
	"image/png"
	"io"
	"regexp"
	"slices"
	"strings"
	"sync"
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

const currentColorOnAnyTheme = "#808080"

var svgShapes = []string{"path", "circle", "ellipse", "rect", "line", "polyline", "polygon"}

var svgNonRenderingContainers = []string{"defs", "clipPath", "mask", "symbol"}

var svgElements = slices.Concat(svgShapes, []string{
	"svg", "g", "defs", "symbol", "use", "title", "desc",
	"linearGradient", "radialGradient", "stop", "clipPath", "mask",
})

var svgStyleProperties = []string{
	"color", "fill", "fill-opacity", "fill-rule", "clip-rule", "opacity",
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
	depth, skipping, nonRendering, seenRoot, keepsShape := 0, 0, 0, false, false
	drawableIDs := map[string]bool{}
	idUses := map[string][]string{}
	var renderedUses []string
	var open []openSVGElement
	var gradients strings.Builder
	body, inGradient, rootTagEnd := &out, 0, 0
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
			isNonRendering := slices.Contains(svgNonRenderingContainers, t.Name.Local)
			if isNonRendering {
				nonRendering++
			}
			isShape := slices.Contains(svgShapes, t.Name.Local)
			if isShape && nonRendering == 0 && inGradient == 0 {
				keepsShape = true
			}
			attrs := keptAttributes(t.Attr)
			element := openSVGElement{
				name:         t.Name.Local,
				id:           valueOf(attrs, "id"),
				keepText:     t.Name.Local == "title" || t.Name.Local == "desc",
				color:        currentColorOnAnyTheme,
				nonRendering: isNonRendering,
				hasShape:     isShape,
			}
			if t.Name.Local == "use" {
				if target, ok := strings.CutPrefix(valueOf(attrs, "href"), "#"); ok && target != "" {
					if nonRendering == 0 && inGradient == 0 {
						renderedUses = append(renderedUses, target)
					} else {
						element.uses = append(element.uses, target)
					}
				}
			}
			if len(open) > 0 {
				element.color = open[len(open)-1].color
			}
			if own := valueOf(attrs, "color"); own != "" && !strings.EqualFold(own, "currentColor") && !strings.EqualFold(own, "inherit") {
				element.color = own
			}
			open = append(open, element)
			if inGradient > 0 || strings.HasSuffix(t.Name.Local, "Gradient") {
				inGradient++
				body = &gradients
			}
			body.WriteString("<" + t.Name.Local)
			if depth == 1 {
				body.WriteString(` xmlns="` + svgNamespace + `"`)
			}
			for _, attr := range attrs {
				if attr.Name.Local == "color" {
					continue
				}
				value := attr.Value
				if strings.EqualFold(value, "currentColor") {
					value = element.color
				}
				body.WriteString(" " + attr.Name.Local + `="`)
				xml.EscapeText(body, []byte(value))
				body.WriteString(`"`)
			}
			body.WriteString(">")
			if depth == 1 {
				rootTagEnd = out.Len()
			}
		case xml.EndElement:
			depth--
			if skipping > 0 {
				skipping--
				continue
			}
			body.WriteString("</" + t.Name.Local + ">")
			closed := open[len(open)-1]
			open = open[:len(open)-1]
			if closed.nonRendering {
				nonRendering--
			}
			if closed.id != "" && isRenderableUseTarget(closed.name) {
				if closed.hasShape {
					drawableIDs[closed.id] = true
				}
				if len(closed.uses) > 0 {
					idUses[closed.id] = append(idUses[closed.id], closed.uses...)
				}
			}
			if !closed.nonRendering && len(open) > 0 && isRenderableUseTarget(open[len(open)-1].name) {
				if closed.hasShape {
					open[len(open)-1].hasShape = true
				}
				if len(closed.uses) > 0 {
					open[len(open)-1].uses = append(open[len(open)-1].uses, closed.uses...)
				}
			}
			if inGradient > 0 {
				inGradient--
				if inGradient == 0 {
					body = &out
				}
			}
		case xml.CharData:
			if skipping == 0 && len(open) > 0 && open[len(open)-1].keepText {
				xml.EscapeText(body, t)
			}
		}
	}
	if !seenRoot {
		return "", errors.New("it holds no <svg> element")
	}
	if !keepsShape && !useDrawsShape(renderedUses, drawableIDs, idUses) {
		return "", errors.New("nothing in it draws: attn keeps shapes and paths only, so convert <text> to paths")
	}
	sanitized := out.String()
	return sanitized[:rootTagEnd] + gradients.String() + sanitized[rootTagEnd:], nil
}

type openSVGElement struct {
	name         string
	id           string
	keepText     bool
	color        string
	nonRendering bool
	hasShape     bool
	uses         []string
}

func isRenderableUseTarget(name string) bool {
	return name == "g" || name == "symbol" || name == "svg" || name == "use" || slices.Contains(svgShapes, name)
}

func useDrawsShape(targets []string, drawableIDs map[string]bool, idUses map[string][]string) bool {
	visited := map[string]bool{}
	queue := slices.Clone(targets)
	for len(queue) > 0 {
		id := queue[0]
		queue = queue[1:]
		if visited[id] {
			continue
		}
		visited[id] = true
		if drawableIDs[id] {
			return true
		}
		queue = append(queue, idUses[id]...)
	}
	return false
}

func valueOf(attrs []xml.Attr, name string) string {
	for _, attr := range attrs {
		if attr.Name.Local == name {
			return attr.Value
		}
	}
	return ""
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

func hasURLPrefix(value string) bool {
	return len(value) >= 4 && strings.EqualFold(value[:4], "url(")
}

func rendererReads(property, value string) bool {
	if value == "" {
		return false
	}
	if !slices.Contains(svgPaintProperties, property) || strings.EqualFold(value, "currentColor") {
		return true
	}
	if hasURLPrefix(value) {
		_, ok := localURL(value, property == "fill" || property == "stroke")
		return ok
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
	if name.Local == "d" {
		return spaceArcFlagsForOksvg(value), true
	}
	if strings.Contains(strings.ToLower(value), "url(") {
		return localURL(value, name.Local == "fill" || name.Local == "stroke")
	}
	if (name.Local == "fill" || name.Local == "stroke") && strings.EqualFold(value, "transparent") {
		return "none", true
	}
	return value, true
}

var svgArcCommand = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`[aA][^A-DF-Za-df-z]*`)
})

var svgArcNumber = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`^[\s,]*([-+]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][-+]?\d+)?)`)
})

var svgArcFlag = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`^[\s,]*([01])`)
})

func spaceArcFlagsForOksvg(path string) string {
	return svgArcCommand().ReplaceAllStringFunc(path, func(command string) string {
		var spaced strings.Builder
		spaced.WriteString(command[:1])
		rest := command[1:]
		for {
			arc, after, ok := cutArc(rest)
			if !ok {
				break
			}
			spaced.WriteString(" " + strings.Join(arc, " "))
			rest = after
		}
		spaced.WriteString(" " + rest)
		return spaced.String()
	})
}

func cutArc(path string) (arc []string, after string, ok bool) {
	number, flag := svgArcNumber(), svgArcFlag()
	for _, argument := range []*regexp.Regexp{number, number, number, flag, flag, number, number} {
		found := argument.FindStringSubmatch(path)
		if found == nil {
			return nil, "", false
		}
		arc = append(arc, found[1])
		path = path[len(found[0]):]
	}
	return arc, path, true
}

func localURL(value string, allowFallback bool) (string, bool) {
	if !hasURLPrefix(value) {
		return "", false
	}
	closeIdx := strings.IndexByte(value[4:], ')')
	if closeIdx < 0 {
		return "", false
	}
	inner := strings.TrimSpace(value[4 : 4+closeIdx])
	if len(inner) >= 2 && ((inner[0] == '\'' && inner[len(inner)-1] == '\'') || (inner[0] == '"' && inner[len(inner)-1] == '"')) {
		inner = inner[1 : len(inner)-1]
	}
	id, local := strings.CutPrefix(inner, "#")
	if !local || id == "" || strings.ContainsFunc(id, func(r rune) bool {
		return !(r == '-' || r == '_' || r == '.' || r == ':' || unicode.IsLetter(r) || unicode.IsDigit(r))
	}) {
		return "", false
	}
	normalized := "url(#" + id + ")"
	fallback := strings.TrimSpace(value[4+closeIdx+1:])
	if fallback == "" {
		return normalized, true
	}
	if !allowFallback {
		return "", false
	}
	switch {
	case strings.EqualFold(fallback, "none"), strings.EqualFold(fallback, "currentColor"), strings.EqualFold(fallback, "transparent"):
		return normalized, true
	default:
		if _, err := oksvg.ParseSVGColor(strings.ToLower(fallback)); err != nil {
			return "", false
		}
		return normalized, true
	}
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
