package modules

import (
	"encoding/json"
	"path"
	"slices"
	"strconv"
	"strings"
	"unicode/utf8"
)

func screenOnlyLuau(s Source) map[string]bool {
	var screenRoots []string
	for _, screen := range s.Manifest.Screens {
		if screen.Script == "" {
			continue
		}
		clean := path.Clean(screen.Script)
		if s.Files.Has(clean) && strings.HasSuffix(clean, ".luau") {
			screenRoots = append(screenRoots, clean)
		}
	}
	screenReached, screenDynamic := walkLuauRequires(screenRoots, s.Files, false)
	if screenDynamic {
		return nil
	}
	var programRoots []string
	seenRoot := map[string]bool{}
	addProgramRoot := func(file string) {
		if !seenRoot[file] && s.Files.Has(file) && strings.HasSuffix(file, ".luau") {
			seenRoot[file] = true
			programRoots = append(programRoots, file)
		}
	}
	for _, declared := range s.Manifest.Programs {
		for _, arg := range declared.Run {
			for _, candidate := range programArgCandidates(arg) {
				addProgramRoot(candidate)
			}
		}
	}
	for file := range s.Files {
		if strings.HasSuffix(file, ".luau") && !screenReached[file] {
			addProgramRoot(file)
		}
	}
	programReached, programDynamic := walkLuauRequires(programRoots, s.Files, true)
	if programDynamic {
		return nil
	}
	screenOnly := map[string]bool{}
	for file := range screenReached {
		if !programReached[file] {
			screenOnly[file] = true
		}
	}
	return screenOnly
}

func programArgCandidates(arg string) []string {
	var raw []string
	raw = append(raw, arg)
	if _, after, ok := strings.Cut(arg, "="); ok && after != "" {
		raw = append(raw, after)
	}
	var out []string
	for _, item := range raw {
		clean := path.Clean(item)
		if strings.HasSuffix(clean, ".luau") {
			out = append(out, clean)
		} else {
			out = append(out, clean+".luau", clean+"/init.luau")
		}
	}
	return out
}

func walkLuauRequires(roots []string, files Files, allowBare bool) (map[string]bool, bool) {
	reached := map[string]bool{}
	queue := slices.Clone(roots)
	for len(queue) > 0 {
		file := queue[0]
		queue = queue[1:]
		if reached[file] {
			continue
		}
		reached[file] = true
		specs, dynamic := scanLuauRequires(string(files[file]))
		if dynamic {
			return nil, true
		}
		for _, spec := range specs {
			for _, target := range resolveLuauRequire(file, spec, files, allowBare) {
				if !reached[target] {
					queue = append(queue, target)
				}
			}
		}
	}
	return reached, false
}

func resolveLuauRequire(fromFile, spec string, files Files, allowBare bool) []string {
	if spec == "" {
		return nil
	}
	mod := luauModulePath(fromFile)
	switch {
	case spec == "." || spec == ".." || strings.HasPrefix(spec, "./") || strings.HasPrefix(spec, "../"):
		if len(mod) == 0 {
			return nil
		}
		target, ok := walkRelSegments(mod[:len(mod)-1], spec)
		if !ok {
			return nil
		}
		return lookupLuauModule(target, files)
	case spec == "@self" || strings.HasPrefix(spec, "@self/"):
		rest := strings.TrimPrefix(strings.TrimPrefix(spec, "@self"), "/")
		target, ok := walkRelSegments(mod, rest)
		if !ok {
			return nil
		}
		return lookupLuauModule(target, files)
	case strings.HasPrefix(spec, "@"):
		trimmed := strings.TrimPrefix(spec, "@")
		alias, rest, _ := strings.Cut(trimmed, "/")
		if alias == "" {
			return nil
		}
		base, ok := resolveLuaurcAlias(fromFile, alias, files)
		if !ok {
			return nil
		}
		target, ok := walkRelSegments(base, rest)
		if !ok {
			return nil
		}
		return lookupLuauModule(target, files)
	case allowBare:
		target, ok := walkRelSegments(nil, spec)
		if !ok {
			return nil
		}
		return lookupLuauModule(target, files)
	default:
		return nil
	}
}

func luauModulePath(file string) []string {
	trimmed := strings.TrimSuffix(path.Clean(file), ".luau")
	var segs []string
	for part := range strings.SplitSeq(trimmed, "/") {
		if part != "" && part != "." {
			segs = append(segs, part)
		}
	}
	if len(segs) > 0 && segs[len(segs)-1] == "init" {
		segs = segs[:len(segs)-1]
	}
	return segs
}

func walkRelSegments(start []string, rel string) ([]string, bool) {
	cur := slices.Clone(start)
	for part := range strings.SplitSeq(rel, "/") {
		switch part {
		case "", ".":
		case "..":
			if len(cur) == 0 {
				return nil, false
			}
			cur = cur[:len(cur)-1]
		default:
			cur = append(cur, part)
		}
	}
	return cur, true
}

func lookupLuauModule(segs []string, files Files) []string {
	if len(segs) == 0 {
		if files.Has("init.luau") {
			return []string{"init.luau"}
		}
		return nil
	}
	base := strings.Join(segs, "/")
	var found []string
	for _, candidate := range []string{base + ".luau", base + "/init.luau"} {
		if files.Has(candidate) {
			found = append(found, candidate)
		}
	}
	if strings.HasSuffix(base, ".luau") && files.Has(base) {
		found = append(found, base)
	}
	return found
}

type luaurcConfig struct {
	Aliases map[string]string `json:"aliases"`
}

func resolveLuaurcAlias(fromFile, alias string, files Files) ([]string, bool) {
	dir := path.Dir(path.Clean(fromFile))
	for {
		cfgPath := ".luaurc"
		var dirSegs []string
		if dir != "." && dir != "" {
			cfgPath = dir + "/.luaurc"
			dirSegs = strings.Split(dir, "/")
		}
		if raw, ok := files[cfgPath]; ok {
			var cfg luaurcConfig
			if json.Unmarshal(raw, &cfg) == nil {
				if target, exists := cfg.Aliases[alias]; exists {
					if strings.HasPrefix(target, "/") {
						return nil, false
					}
					return walkRelSegments(dirSegs, target)
				}
			}
		}
		if dir == "." || dir == "" || dir == "/" {
			return nil, false
		}
		dir = path.Dir(dir)
	}
}

type luauScanner struct {
	src string
	pos int
}

func scanLuauRequires(src string) ([]string, bool) {
	sc := luauScanner{src: src}
	var specs []string
	var interpBraces []int
	prev := byte(0)

	for sc.pos < len(sc.src) {
		sc.skipSpaceAndComments()
		if sc.pos >= len(sc.src) {
			break
		}
		ch := sc.src[sc.pos]

		if len(interpBraces) > 0 {
			if ch == '{' {
				interpBraces[len(interpBraces)-1]++
				sc.pos++
				prev = ch
				continue
			}
			if ch == '}' {
				interpBraces[len(interpBraces)-1]--
				sc.pos++
				if interpBraces[len(interpBraces)-1] == 0 {
					interpBraces = interpBraces[:len(interpBraces)-1]
					if sc.scanInterpolatedBody(&interpBraces) {
						prev = '`'
					}
					continue
				}
				prev = ch
				continue
			}
		}

		if ch == '"' || ch == '\'' {
			if _, ok := sc.readQuotedString(ch); !ok {
				return nil, true
			}
			prev = ch
			continue
		}
		if ch == '`' {
			sc.pos++
			sc.scanInterpolatedBody(&interpBraces)
			prev = '`'
			continue
		}
		if ch == '[' {
			if level := sc.longBracketLevel(); level >= 0 {
				if _, ok := sc.readLongBracket(level); !ok {
					return nil, true
				}
				prev = ']'
				continue
			}
		}

		if isIdentStart(ch) {
			ident := sc.readIdent()
			if ident == "require" && prev != '.' && prev != ':' {
				saved := sc.pos
				sc.skipSpaceAndComments()
				if sc.pos >= len(sc.src) {
					return nil, true
				}
				next := sc.src[sc.pos]
				switch {
				case next == '(':
					sc.pos++
					sc.skipSpaceAndComments()
					val, ok := sc.readPlainString()
					if !ok {
						return nil, true
					}
					sc.skipSpaceAndComments()
					if sc.pos >= len(sc.src) || sc.src[sc.pos] != ')' {
						return nil, true
					}
					sc.pos++
					specs = append(specs, val)
					prev = ')'
					continue
				case next == '"' || next == '\'' || (next == '[' && sc.longBracketLevel() >= 0):
					val, ok := sc.readPlainString()
					if !ok {
						return nil, true
					}
					specs = append(specs, val)
					prev = next
					continue
				case next == '=' || next == ':':
					sc.pos = saved
				default:
					return nil, true
				}
			}
			prev = 'a'
			continue
		}

		if ch == '.' && sc.pos+1 < len(sc.src) && sc.src[sc.pos+1] == '.' {
			sc.pos += 2
			if sc.pos < len(sc.src) && sc.src[sc.pos] == '.' {
				sc.pos++
			}
			prev = 0
			continue
		}
		if ch == ':' && sc.pos+1 < len(sc.src) && sc.src[sc.pos+1] == ':' {
			sc.pos += 2
			prev = 0
			continue
		}
		sc.pos++
		prev = ch
	}
	return specs, false
}

func (sc *luauScanner) scanInterpolatedBody(interpBraces *[]int) bool {
	for sc.pos < len(sc.src) {
		ch := sc.src[sc.pos]
		if ch == '\\' {
			sc.pos += 2
			continue
		}
		if ch == '`' {
			sc.pos++
			return true
		}
		if ch == '{' {
			sc.pos++
			*interpBraces = append(*interpBraces, 1)
			return false
		}
		sc.pos++
	}
	return true
}

func (sc *luauScanner) skipSpaceAndComments() {
	for sc.pos < len(sc.src) {
		ch := sc.src[sc.pos]
		if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' || ch == '\f' || ch == '\v' {
			sc.pos++
			continue
		}
		if ch == '-' && sc.pos+1 < len(sc.src) && sc.src[sc.pos+1] == '-' {
			sc.pos += 2
			if level := sc.longBracketLevel(); level >= 0 {
				if _, ok := sc.readLongBracket(level); !ok {
					sc.pos = len(sc.src)
				}
				continue
			}
			for sc.pos < len(sc.src) && sc.src[sc.pos] != '\n' {
				sc.pos++
			}
			continue
		}
		break
	}
}

func (sc *luauScanner) readPlainString() (string, bool) {
	if sc.pos >= len(sc.src) {
		return "", false
	}
	ch := sc.src[sc.pos]
	if ch == '"' || ch == '\'' {
		return sc.readQuotedString(ch)
	}
	if ch == '[' {
		if level := sc.longBracketLevel(); level >= 0 {
			return sc.readLongBracket(level)
		}
	}
	return "", false
}

func (sc *luauScanner) longBracketLevel() int {
	if sc.pos >= len(sc.src) || sc.src[sc.pos] != '[' {
		return -1
	}
	i := sc.pos + 1
	for i < len(sc.src) && sc.src[i] == '=' {
		i++
	}
	if i < len(sc.src) && sc.src[i] == '[' {
		return i - sc.pos - 1
	}
	return -1
}

func (sc *luauScanner) readLongBracket(level int) (string, bool) {
	sc.pos += level + 2
	if sc.pos < len(sc.src) && sc.src[sc.pos] == '\r' {
		sc.pos++
	}
	if sc.pos < len(sc.src) && sc.src[sc.pos] == '\n' {
		sc.pos++
	}
	closing := "]" + strings.Repeat("=", level) + "]"
	end := strings.Index(sc.src[sc.pos:], closing)
	if end < 0 {
		sc.pos = len(sc.src)
		return "", false
	}
	val := sc.src[sc.pos : sc.pos+end]
	sc.pos += end + len(closing)
	return val, true
}

func (sc *luauScanner) readQuotedString(quote byte) (string, bool) {
	sc.pos++
	var b strings.Builder
	for sc.pos < len(sc.src) {
		ch := sc.src[sc.pos]
		if ch == quote {
			sc.pos++
			return b.String(), true
		}
		if ch == '\n' || ch == '\r' {
			return "", false
		}
		if ch != '\\' {
			b.WriteByte(ch)
			sc.pos++
			continue
		}
		sc.pos++
		if sc.pos >= len(sc.src) {
			return "", false
		}
		esc := sc.src[sc.pos]
		sc.pos++
		switch esc {
		case 'a':
			b.WriteByte('\a')
		case 'b':
			b.WriteByte('\b')
		case 'f':
			b.WriteByte('\f')
		case 'n':
			b.WriteByte('\n')
		case 'r':
			b.WriteByte('\r')
		case 't':
			b.WriteByte('\t')
		case 'v':
			b.WriteByte('\v')
		case '\\', '"', '\'':
			b.WriteByte(esc)
		case '\n':
			b.WriteByte('\n')
		case '\r':
			if sc.pos < len(sc.src) && sc.src[sc.pos] == '\n' {
				sc.pos++
			}
			b.WriteByte('\n')
		case 'z':
			for sc.pos < len(sc.src) && (sc.src[sc.pos] == ' ' || sc.src[sc.pos] == '\t' || sc.src[sc.pos] == '\r' || sc.src[sc.pos] == '\n' || sc.src[sc.pos] == '\f' || sc.src[sc.pos] == '\v') {
				sc.pos++
			}
		case 'x':
			if sc.pos+2 > len(sc.src) {
				return "", false
			}
			v, err := strconv.ParseUint(sc.src[sc.pos:sc.pos+2], 16, 8)
			if err != nil {
				return "", false
			}
			b.WriteByte(byte(v))
			sc.pos += 2
		case 'u':
			if sc.pos >= len(sc.src) || sc.src[sc.pos] != '{' {
				return "", false
			}
			sc.pos++
			end := strings.IndexByte(sc.src[sc.pos:], '}')
			if end <= 0 {
				return "", false
			}
			v, err := strconv.ParseUint(sc.src[sc.pos:sc.pos+end], 16, 32)
			if err != nil || !utf8.ValidRune(rune(v)) {
				return "", false
			}
			b.WriteRune(rune(v))
			sc.pos += end + 1
		default:
			if esc >= '0' && esc <= '9' {
				n := int(esc - '0')
				for range 2 {
					if sc.pos < len(sc.src) && sc.src[sc.pos] >= '0' && sc.src[sc.pos] <= '9' {
						n = n*10 + int(sc.src[sc.pos]-'0')
						sc.pos++
					} else {
						break
					}
				}
				if n > 255 {
					return "", false
				}
				b.WriteByte(byte(n))
			} else {
				b.WriteByte(esc)
			}
		}
	}
	return "", false
}

func (sc *luauScanner) readIdent() string {
	start := sc.pos
	for sc.pos < len(sc.src) && isIdentPart(sc.src[sc.pos]) {
		sc.pos++
	}
	return sc.src[start:sc.pos]
}

func isIdentStart(ch byte) bool {
	return (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') || ch == '_'
}

func isIdentPart(ch byte) bool {
	return isIdentStart(ch) || (ch >= '0' && ch <= '9')
}
