package protocol

import (
	"encoding/binary"
	"fmt"
	"slices"
)

const BinaryFrameTypePtyOutput byte = 0x01

const BinaryFrameTypeKittyImage byte = 0x02

const BinaryFrameTypeCourier byte = 0x03

const BinaryFrameTypeChatRows byte = 0x04

const BinaryFrameTypePart byte = 0x05

const BinaryFrameTypeFileChunk byte = 0x06

const HomeGatewayPartsAPI = 29

const binaryPtyHeaderBytes = 1 + 1 + 4

func PtyOutputFrameHeaderBytes(terminalID TerminalID) int {
	return binaryPtyHeaderBytes + len(terminalID)
}

const binaryKittyImageHeaderBytes = 1 + 1 + 4 + 8 + 4 + 4 + 1

const (
	KittyImageFormatCodeRGB       byte = 0
	KittyImageFormatCodeRGBA      byte = 1
	KittyImageFormatCodeGrayAlpha byte = 2
	KittyImageFormatCodeGray      byte = 3
)

var kittyImageFormatNames = [...]string{
	KittyImageFormatCodeRGB:       "rgb",
	KittyImageFormatCodeRGBA:      "rgba",
	KittyImageFormatCodeGrayAlpha: "gray_alpha",
	KittyImageFormatCodeGray:      "gray",
}

func KittyImageFormatName(code byte) (string, bool) {
	if int(code) >= len(kittyImageFormatNames) {
		return "", false
	}
	return kittyImageFormatNames[code], true
}

func KittyImageFormatNames() []string {
	return slices.Clone(kittyImageFormatNames[:])
}

func EncodeKittyImageFrame(terminalID TerminalID, imageID uint32, generation uint64, width, height uint32, format byte, pixels []byte) ([]byte, error) {
	if len(terminalID) == 0 || len(terminalID) > 255 {
		return nil, fmt.Errorf("terminal id length %d out of range [1,255]", len(terminalID))
	}
	if _, ok := KittyImageFormatName(format); !ok {
		return nil, fmt.Errorf("unknown kitty image format code %d", format)
	}
	if len(pixels) == 0 {
		return nil, fmt.Errorf("kitty image %d carries no pixels for its %dx%d header", imageID, width, height)
	}
	frame := make([]byte, binaryKittyImageHeaderBytes+len(terminalID)+len(pixels))
	frame[0] = BinaryFrameTypeKittyImage
	frame[1] = byte(len(terminalID))
	offset := 2 + copy(frame[2:], terminalID)
	binary.BigEndian.PutUint32(frame[offset:], imageID)
	binary.BigEndian.PutUint64(frame[offset+4:], generation)
	binary.BigEndian.PutUint32(frame[offset+12:], width)
	binary.BigEndian.PutUint32(frame[offset+16:], height)
	frame[offset+20] = format
	copy(frame[offset+21:], pixels)
	return frame, nil
}

type KittyImageFrame struct {
	TerminalID TerminalID
	ImageID    uint32
	Generation uint64
	Width      uint32
	Height     uint32
	Format     byte
	Pixels     []byte
}

func DecodeKittyImageFrame(frame []byte) (KittyImageFrame, error) {
	if len(frame) < binaryKittyImageHeaderBytes+1 {
		return KittyImageFrame{}, fmt.Errorf("frame too short: %d bytes", len(frame))
	}
	if frame[0] != BinaryFrameTypeKittyImage {
		return KittyImageFrame{}, fmt.Errorf("unknown binary frame type 0x%02x", frame[0])
	}
	idLen := int(frame[1])
	if idLen == 0 || len(frame) <= binaryKittyImageHeaderBytes+idLen {
		return KittyImageFrame{}, fmt.Errorf("frame too short for id length %d: %d bytes", idLen, len(frame))
	}
	offset := 2 + idLen
	format := frame[offset+20]
	if _, ok := KittyImageFormatName(format); !ok {
		return KittyImageFrame{}, fmt.Errorf("unknown kitty image format code %d", format)
	}
	return KittyImageFrame{
		TerminalID: TerminalID(frame[2:offset]),
		ImageID:    binary.BigEndian.Uint32(frame[offset:]),
		Generation: binary.BigEndian.Uint64(frame[offset+4:]),
		Width:      binary.BigEndian.Uint32(frame[offset+12:]),
		Height:     binary.BigEndian.Uint32(frame[offset+16:]),
		Format:     format,
		Pixels:     frame[binaryKittyImageHeaderBytes+idLen:],
	}, nil
}

func EncodePtyOutputFrame(terminalID TerminalID, seq uint32, data []byte) ([]byte, error) {
	if len(terminalID) == 0 || len(terminalID) > 255 {
		return nil, fmt.Errorf("terminal id length %d out of range [1,255]", len(terminalID))
	}
	frame := make([]byte, binaryPtyHeaderBytes+len(terminalID)+len(data))
	frame[0] = BinaryFrameTypePtyOutput
	frame[1] = byte(len(terminalID))
	offset := 2 + copy(frame[2:], terminalID)
	binary.BigEndian.PutUint32(frame[offset:], seq)
	copy(frame[offset+4:], data)
	return frame, nil
}

func DecodePtyOutputFrame(frame []byte) (terminalID TerminalID, seq uint32, data []byte, err error) {
	if len(frame) < binaryPtyHeaderBytes+1 {
		return "", 0, nil, fmt.Errorf("frame too short: %d bytes", len(frame))
	}
	if frame[0] != BinaryFrameTypePtyOutput {
		return "", 0, nil, fmt.Errorf("unknown binary frame type 0x%02x", frame[0])
	}
	idLen := int(frame[1])
	if idLen == 0 || len(frame) < binaryPtyHeaderBytes+idLen {
		return "", 0, nil, fmt.Errorf("frame too short for id length %d: %d bytes", idLen, len(frame))
	}
	terminalID = TerminalID(frame[2 : 2+idLen])
	seq = binary.BigEndian.Uint32(frame[2+idLen:])
	data = frame[binaryPtyHeaderBytes+idLen:]
	return terminalID, seq, data, nil
}

const binaryCourierHeaderBytes = 1 + 1 + 4 + 1

const courierFresh byte = 1

// MaxFrameID is the longest courier or request id a frame carries: its length is one byte.
const MaxFrameID = 255

type CourierFrame struct {
	Courier string
	N       int
	Fresh   bool
	Load    []byte
}

func EncodeCourierFrame(f CourierFrame) ([]byte, error) {
	if len(f.Courier) == 0 || len(f.Courier) > MaxFrameID {
		return nil, fmt.Errorf("courier id length %d out of range [1,%d]", len(f.Courier), MaxFrameID)
	}
	frame := make([]byte, binaryCourierHeaderBytes+len(f.Courier)+len(f.Load))
	frame[0] = BinaryFrameTypeCourier
	frame[1] = byte(len(f.Courier))
	offset := 2 + copy(frame[2:], f.Courier)
	binary.BigEndian.PutUint32(frame[offset:], uint32(f.N))
	if f.Fresh {
		frame[offset+4] = courierFresh
	}
	copy(frame[offset+5:], f.Load)
	return frame, nil
}

func DecodeCourierFrame(frame []byte) (CourierFrame, error) {
	if len(frame) < binaryCourierHeaderBytes+1 || frame[0] != BinaryFrameTypeCourier {
		return CourierFrame{}, fmt.Errorf("not a courier frame: %d bytes", len(frame))
	}
	idLen := int(frame[1])
	if idLen == 0 || len(frame) < binaryCourierHeaderBytes+idLen {
		return CourierFrame{}, fmt.Errorf("courier frame too short for id length %d: %d bytes", idLen, len(frame))
	}
	offset := 2 + idLen
	return CourierFrame{
		Courier: string(frame[2:offset]),
		N:       int(binary.BigEndian.Uint32(frame[offset:])),
		Fresh:   frame[offset+4]&courierFresh != 0,
		Load:    frame[offset+5:],
	}, nil
}

type FileChunkFrame struct {
	RequestID string
	Bytes     []byte
}

func EncodeFileChunkFrame(f FileChunkFrame) ([]byte, error) {
	return encodeRequestFrame(BinaryFrameTypeFileChunk, f.RequestID, f.Bytes)
}

func DecodeFileChunkFrame(frame []byte) (FileChunkFrame, error) {
	request, content, err := decodeRequestFrame(BinaryFrameTypeFileChunk, frame)
	return FileChunkFrame{RequestID: request, Bytes: content}, err
}

type ChatRowsFrame struct {
	RequestID string
	Page      []byte
}

func EncodeChatRowsFrame(f ChatRowsFrame) ([]byte, error) {
	return encodeRequestFrame(BinaryFrameTypeChatRows, f.RequestID, f.Page)
}

func DecodeChatRowsFrame(frame []byte) (ChatRowsFrame, error) {
	request, page, err := decodeRequestFrame(BinaryFrameTypeChatRows, frame)
	return ChatRowsFrame{RequestID: request, Page: page}, err
}

func encodeRequestFrame(frameType byte, request string, body []byte) ([]byte, error) {
	if len(request) > MaxFrameID {
		return nil, fmt.Errorf("request id length %d past %d", len(request), MaxFrameID)
	}
	frame := make([]byte, 2+len(request)+len(body))
	frame[0], frame[1] = frameType, byte(len(request))
	copy(frame[2+copy(frame[2:], request):], body)
	return frame, nil
}

func decodeRequestFrame(frameType byte, frame []byte) (request string, body []byte, err error) {
	if len(frame) < 2 || frame[0] != frameType || len(frame) < 2+int(frame[1]) {
		return "", nil, fmt.Errorf("not a frame of type %#02x: %d bytes", frameType, len(frame))
	}
	offset := 2 + int(frame[1])
	return string(frame[2:offset]), frame[offset:], nil
}
