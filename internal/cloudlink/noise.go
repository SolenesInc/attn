package cloudlink

const noiseTagSize = 16

// MaxMessageBytes is the largest Home Gateway message that fits one Cloud Relay frame once sealed.
const MaxMessageBytes = maxCloudRelayFrame - envelopeHeader - noiseTagSize
