package cloudlink

const envelopeHeader = 6

// maxCloudRelayFrame is the home's cap on one frame, from the wire contract. It keeps a frame inside one Noise message (65,535 bytes).
const maxCloudRelayFrame = 64 << 10
