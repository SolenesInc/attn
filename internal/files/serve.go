package files

import (
	"errors"
	"fmt"
	"io"
	"net/http"
	"strconv"
	"strings"
)

func Serve(w http.ResponseWriter, r *http.Request, file File) {
	info := file.Info()
	from, length, partial, err := requestedRange(r.Header.Get("Range"), info.Bytes)
	if err != nil {
		w.Header().Set("Content-Range", fmt.Sprintf("bytes */%d", info.Bytes))
		http.Error(w, err.Error(), http.StatusRequestedRangeNotSatisfiable)
		return
	}
	stream, err := file.Read(r.Context(), from, length)
	if err != nil {
		status := http.StatusBadGateway
		if errors.Is(err, ErrChanged) {
			status = http.StatusConflict
		}
		http.Error(w, err.Error(), status)
		return
	}
	defer stream.Close()
	header := w.Header()
	header.Set("Content-Type", servedType(info.MediaType))
	header.Set("Content-Length", strconv.FormatInt(length, 10))
	header.Set("Accept-Ranges", "bytes")
	status := http.StatusOK
	if partial {
		header.Set("Content-Range", fmt.Sprintf("bytes %d-%d/%d", from, from+length-1, info.Bytes))
		status = http.StatusPartialContent
	}
	w.WriteHeader(status)
	if _, err := io.Copy(w, stream); err != nil {
		panic(http.ErrAbortHandler)
	}
}

func servedType(mediaType string) string {
	family, _, _ := strings.Cut(mediaType, "/")
	if mediaType != "image/svg+xml" && (family == "image" || family == "video" || family == "audio") {
		return mediaType
	}
	return "application/octet-stream"
}

var errRange = errors.New("the file does not hold that range")

func requestedRange(header string, size int64) (from, length int64, partial bool, err error) {
	spec, bytes := strings.CutPrefix(header, "bytes=")
	first, last, ranged := strings.Cut(strings.TrimSpace(spec), "-")
	if !bytes || !ranged || strings.Contains(spec, ",") {
		return 0, size, false, nil
	}
	start, startErr := strconv.ParseUint(first, 10, 63)
	end, endErr := strconv.ParseUint(last, 10, 63)
	switch {
	case first == "" && endErr == nil:
		if end == 0 || size == 0 {
			return 0, 0, false, errRange
		}
		length = min(int64(end), size)
		return size - length, length, true, nil
	case startErr != nil || last != "" && (endErr != nil || end < start):
		return 0, size, false, nil
	case int64(start) >= size:
		return 0, 0, false, errRange
	case last == "":
		return int64(start), size - int64(start), true, nil
	default:
		return int64(start), min(int64(end), size-1) - int64(start) + 1, true, nil
	}
}
