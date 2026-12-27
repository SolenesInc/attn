package cloudlink

// MaxPushPlaintextBytes is the largest JSON plaintext that fits both APNs and FCM after sealing: APNs 4,096 B cap
// - 111 B alert JSON wrapper = 3,985 base64url chars = 2,988 B sealed (stricter than FCM's 3,069 B, so fitting
// APNs fits both) - 36 B push key overhead (8 B key id + 12 B nonce + 16 B tag) = 2,952 B.
const MaxPushPlaintextBytes = 2952
