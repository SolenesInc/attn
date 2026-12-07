# Cloud Relay contract

Version 1. Attn Cloud serves it at `https://cloud.attn.codes`.

A Cloud Relay connects a phone to the attn daemon on a person's computer. The daemon (the **home**) dials out to the Cloud Relay and phones (**devices**) dial in. The Cloud Relay routes bytes between them without reading them: the home and each device run a Noise session end to end inside the frames described here, so the Cloud Relay only sees connection ids and ciphertext.

Each home has one Cloud Relay, named by its `home_id`. Every socket of that home, and of its devices, ends in that Cloud Relay.

attn owns this contract, because attn's clients are what it binds: the daemon's cloud link (`internal/cloudlink`) and the phone's link (`mobile/core/src/link.ts`, which the phone app in `mobile/app` runs). Any server that behaves as this document says is a Cloud Relay.

To check a Cloud Relay, run the conformance suite against a fresh Cloud Relay of your own, because each run uses up the day's new homes:

```sh
ATTN_CLOUD_RELAY_URL=http://127.0.0.1:<port> go test -count=1 ./internal/cloudlink/cloudrelaytest
```

attn runs the same suite against its own stand-in Cloud Relay (`internal/testworld/cloud.go`), and `internal/cloudlink/testdata/cloud_relay_vectors.json` pins the bytes for both clients. A change to this document changes the suite in the same commit.

```mermaid
sequenceDiagram
  participant H as Home (daemon)
  participant R as Cloud Relay (home_id)
  participant D as Device (phone)
  H->>R: POST /v1/homes {home_sign_pub, name, sig}
  R-->>H: {home_id}
  H->>R: WSS /v1/homes/{home_id}/home
  R-->>H: challenge(nonce)
  H->>R: auth(sig)
  R-->>H: ready
  H->>R: allowlist({devices, pairings})
  R-->>H: allowlist (applied)
  D->>R: WSS /v1/homes/{home_id}/device?device_sign_pub=…
  R-->>D: challenge(nonce)
  D->>R: auth(sig, or sig + relay token while pairing)
  R-->>D: ready(conn_id), presence(online)
  R-->>H: open(conn_id, device_sign_pub)
  D->>R: data(conn_id, ciphertext)
  R-->>H: data(conn_id, ciphertext)
  H->>R: data(conn_id, ciphertext)
  R-->>D: data(conn_id, ciphertext)
```

## Encodings

- Keys are Ed25519 public keys, 32 bytes. Signatures are Ed25519, 64 bytes.
- In JSON and URLs, keys and signatures are **base64url without padding** (RFC 4648 §5). A key is 43 characters.
- `home_id` is the first 16 bytes of `SHA-256(home_sign_pub)`, as lowercase base32 without padding (RFC 4648 alphabet `a-z2-7`): 26 characters. A client can compute it, but it uses the value the Cloud Relay returns.
- Integers in frames are big-endian.

## HTTP errors

Every HTTP error has a JSON body:

```json
{
  "error": {
    "code": "unknown_home",
    "message": "home wzq3e4zlgbyopf77p4g6axtbwq is not registered"
  }
}
```

Clients branch on `code`. `message` is for people and may change.

| Status | `code`                 | When                                                                             |
| ------ | ---------------------- | -------------------------------------------------------------------------------- |
| 400    | `bad_request`          | a malformed body, key, signature or name; the message names the field            |
| 401    | `bad_signature`        | a registration or push token signature does not verify                           |
| 403    | `device_not_allowed`   | a push token's device is not on the home's allowlist                             |
| 404    | `unknown_home`         | no home is registered under that `home_id`                                       |
| 404    | `not_found`            | no such route                                                                    |
| 405    | `method_not_allowed`   | wrong method on a known route                                                    |
| 426    | `upgrade_required`     | a WebSocket route was called without `Upgrade: websocket`                        |
| 429    | `registration_limited` | the day's new Cloud Relays are used up; the message names the limit and when it resets |

## Version

```
GET /v1/version
```

Response `200`:

```json
{ "commit": "28fd33201b5f4c7e8a9d0c1b2a3f4e5d6c7b8a90", "envelope_version": 1, "push_silent": true }
```

`commit` is the Git commit of the running Cloud Relay. `envelope_version` is the envelope version the Cloud Relay speaks. `push_silent` is optional and defaults to `false`; when `true`, the Cloud Relay honors `"silent": true` on `push` frames. A home checks `push_silent` before sending a silent push so an older Cloud Relay does not deliver it as an audible alert. No authentication.

## Registration

```
POST /v1/homes
content-type: application/json

{ "home_sign_pub": "<key>", "name": "Victor's Mac", "sig": "<signature>" }
```

`sig` signs the UTF-8 bytes of:

```
attn-cloud/v1 register\n<home_sign_pub>\n<name>
```

where `<home_sign_pub>` is the same base64url string as in the body. `name` is 1 to 100 characters.

Response `200`:

```json
{ "home_id": "wzq3e4zlgbyopf77p4g6axtbwq" }
```

Registration is idempotent by key: the same `home_sign_pub` always gets the same `home_id`, so a home retries freely. A later registration with the same key replaces the stored `name`.

At most 100 new relays are created per UTC day, across Attn Cloud. Past that, a key with no Cloud Relay gets `429`:

```json
{
  "error": {
    "code": "registration_limited",
    "message": "100 new relays today, the limit is 100; try after 00:00 UTC"
  }
}
```

A key that already has a Cloud Relay never counts and is never refused. A home that gets `429` keeps retrying, and it can register after 00:00 UTC.

### Deletion

A Cloud Relay deletes itself 180 days after its home last registered or authenticated, unless a home is live at that moment, in which case the 180 days start again. Deletion closes every socket with `4410` and removes everything the Cloud Relay stored: the home's key and name, the allowlist and the push tokens.

A deleted Cloud Relay answers `404 unknown_home`. A home that gets this registers again and receives the same `home_id`, because the id comes from its key. This counts as a new Cloud Relay. The home then sends its allowlist, as on every connect, so its phones are admitted again. Each phone must register its push token again, and until it does, a `push` frame for it gets `push_no_token`. The phone registers each time it connects to its home.

## Sockets

Both sockets are WebSockets that carry binary frames. The only text frame is the heartbeat (see [Heartbeats and presence](#heartbeats-and-presence)).

### Home socket

```
GET /v1/homes/{home_id}/home      (WebSocket upgrade)
```

Refused with `404 unknown_home` before registration.

### Device socket

```
GET /v1/homes/{home_id}/device?device_sign_pub=<key>      (WebSocket upgrade)
```

Admitted when `device_sign_pub` is on the home's allowlist, or when a pairing window is open (see [`allowlist`](#allowlist)). A device admitted only by a window still has to pass the check in [Authentication](#authentication) before the home hears of it. Otherwise the Cloud Relay accepts the upgrade and closes the socket at once with `4403` and the reason `device is not on the home's allowlist and no pairing window is open`, before any frame. It does not answer HTTP 403, because a WebView's WebSocket reports a refused upgrade only as `1006`, the same as a network failure, and a phone revoked while it was offline must be able to tell that it was revoked. One device may hold several sockets to one Cloud Relay, one per pairing (one per home profile).

### Authentication

On both sockets the Cloud Relay sends `challenge` first. The client answers with one `auth` frame and waits for `ready` before sending anything else.

The `auth` payload is the client's signature, 64 bytes, over:

```
"attn-cloud/v1 auth home\n<home_id>\n" || nonce        (home socket, signed with the home key)
"attn-cloud/v1 auth device\n<home_id>\n" || nonce      (device socket, signed with device_sign_pub's key)
```

where the prefix is UTF-8 and `nonce` is the 32 raw bytes of the challenge payload.

On a device socket the payload may be 96 bytes: the signature, then a 32-byte relay token. A device sends the token while it is pairing. A device on the allowlist may send one too, and the Cloud Relay ignores it.

A bad signature, a payload of any other length, or any frame other than `auth` before `ready`, closes the socket with `4401`.

A device that is not on the allowlist goes live only when, at the moment of its `auth` frame, the SHA-256 of its token equals the `token_hash` of a pairing whose `until` is still ahead. Otherwise the Cloud Relay closes the socket with `4403`, with one of these reasons, and the home hears nothing of that socket:

| Reason                                                                | When                                                |
| --------------------------------------------------------------------- | --------------------------------------------------- |
| `pairing needs a relay token; update the attn app`                    | a pairing is live and the payload has no token      |
| `relay token matches no open pairing`                                 | a pairing is live and the token matches no live one |
| `device is not on the home's allowlist and no pairing window is open` | no window is open any more                          |

The relay token is opaque to the Cloud Relay. The home and the phone both derive it from the secret in the QR code that pairs them, which the Cloud Relay never sees:

```
relay token = HKDF-SHA256(ikm = QR secret, salt = empty, info = "attn-cloud/v1 relay token", 32 bytes)
```

The Cloud Relay keeps only the hash it receives from the home, and neither stores nor logs the token. The token only grants admission: the home still authenticates every device in the Noise handshake.

When a home authenticates, the Cloud Relay closes any older authenticated home socket with `4409`, sends `ready`, sends `open` for every device already connected, and sends `presence` online to every device.

When a device authenticates, the Cloud Relay sends it `ready` carrying its `conn_id`, then `presence`, and sends the home `open`.

## Frames

Every binary frame is an envelope:

```
 0        1        2                          6
+--------+--------+--------+--------+--------+--------+-----------
| version| type   |        conn_id (u32 BE)           | payload …
+--------+--------+--------+--------+--------+--------+-----------
```

`version` is `1`. The Cloud Relay closes a socket that sends any other version with `4400` and the reason `envelope version N unsupported; relay speaks 1`. While a Cloud Relay updates, old and new code can run side by side for about five minutes, so a client that receives that close reconnects instead of failing.

`conn_id` names one device socket. The Cloud Relay assigns it, it is never `0`, and it is unique among the Cloud Relay's open sockets. Frames that are not about one device carry `0`.

| type | name        | direction                  | conn_id                        | payload                                              |
| ---- | ----------- | -------------------------- | ------------------------------ | ---------------------------------------------------- |
| 1    | `challenge` | Cloud Relay → home, device       | 0                              | 32-byte nonce                                        |
| 2    | `auth`      | home, device → Cloud Relay       | 0                              | signature, and a device's relay token                |
| 3    | `ready`     | Cloud Relay → home, device       | home: 0; device: its `conn_id` | empty                                                |
| 4    | `open`      | Cloud Relay → home               | the device                     | its 32-byte `device_sign_pub`                        |
| 5    | `data`      | home ↔ Cloud Relay ↔ device      | the device                     | opaque bytes                                         |
| 6    | `close`     | home → Cloud Relay, Cloud Relay → home | the device                     | empty                                                |
| 7    | `allowlist` | home → Cloud Relay; Cloud Relay → home | 0                              | JSON (home → Cloud Relay); empty (Cloud Relay → home)            |
| 8    | `presence`  | Cloud Relay → device             | the device                     | 1 byte: `1` home online, `0` home offline            |
| 9    | `error`     | Cloud Relay → home, device       | 0                              | JSON `{"code", "message"}`                           |
| 10   | `push`      | home → Cloud Relay               | 0                              | JSON (see [Push notifications](#push-notifications)) |

### `data`

A device sends `data` with its own `conn_id` (from `ready`). Any other `conn_id` closes it with `4400`. The Cloud Relay forwards the frame unchanged to the home, so the home reads the sender from `conn_id`.

The home sends `data` with the target device's `conn_id`. The Cloud Relay forwards it unchanged to that device. If no such device is connected, the Cloud Relay answers the home with `close` for that `conn_id`.

A device that sends `data` while its home is offline gets `presence` `0` back, and the frame is dropped.

The Cloud Relay never reads, buffers or retries the payload. Each side caps its own frames; the home caps a frame at 64 KiB.

### The handshake inside `data`

The Cloud Relay forwards these bytes without reading them. They bind the home and the phone, and `internal/cloudlink/testdata/noise_vectors.json` pins them for both.

A phone's first `data` frame on a socket is one byte naming the handshake kind, then Noise msg1. Every handshake is `Noise_IKpsk2_25519_ChaChaPoly_SHA256`, with the home's Noise key from the QR code as the responder's static key and this prologue, where the key is 32 raw bytes:

```
"attn-cloud/v1 noise\n" || device_sign_pub
```

| Kind | msg1 payload (JSON) | psk |
| ---- | ------------------- | --- |
| 3, paired | `profile_id`, `mlkem_ek` | HKDF of the ML-KEM-768 shared key |
| 4, pair | `pairing_id`, `device_name`, `mlkem_ek` | HKDF of the ML-KEM-768 shared key ‖ the QR secret |

Kinds 1 (paired) and 2 (pair) were classical handshakes, without ML-KEM. The home never answers them, so a phone app from before kinds 3 and 4 hits its own connect deadline, ends its link without revoking the pairing, and retries until the app is updated; then the pairing works again. The home reads the refused msg1 for what it names and marks only that with `old_phone_app` in `phones_updated`: the live pairing code a kind 2 names, or the phone's pairing with the profile a kind 1 names. A claim it cannot read marks nothing. The home logs every refusal. A later kind 3 or 4 from that phone clears its pairing's mark.

The phone makes a fresh ML-KEM-768 key for each handshake and sends its 1184-byte encapsulation key as `mlkem_ek`, base64url. The home encapsulates to it and sets the psk before it writes msg2:

```
psk = HKDF-SHA256(ikm = shared key || QR secret while pairing, salt = empty, info = "attn-cloud/v1 noise psk", 32 bytes)
```

The home's reply is one `data` frame: the 1088-byte ML-KEM-768 ciphertext, then msg2. The phone decapsulates, sets the same psk and reads msg2. A changed ciphertext gives the two sides different psks, so msg2 fails to decrypt.

A home that refuses a handshake of kind 3 or 4, because the phone has no pairing with that profile, presents another Noise key, or names a used or expired pairing code, sends an empty `data` frame and then `close`. A home from before the hybrid kinds sends `close` with no `data`, so a phone whose msg1 gets close `4000` with no reply tells the user to update attn on the home.

### `close`

Home → Cloud Relay: close that device's socket, with `4000`. Cloud Relay → home: that device's socket is gone, or a `data` frame named a device that is not connected.

### `allowlist`

The home sends the full list of devices allowed to connect, replacing the previous one:

```json
{
  "devices": ["<device_sign_pub>", "…"],
  "pairings": [{ "token_hash": "<base64url>", "until": 1793600000000 }]
}
```

`pairings` holds one entry per open pairing window. `token_hash` is the SHA-256 of the window's relay token, 32 bytes in base64url. `until` is Unix time in milliseconds. While `now < until` for any entry, devices not on the list get their upgrade, so a new phone can reach its `auth` frame, and a device whose token matches a live entry goes live. The home sends the list again on every connect and after every pairing or revoke, and takes a window off the list as soon as its pairing completes.

`pairings` is optional, and when absent or `null` means no window is open.

The Cloud Relay stores the list, closes every device socket that the new list no longer admits with `4403` (sending the home `close` for each; a socket that is live stays only while its device is on the list or the pairing of its token is live), deletes the push tokens of devices no longer on the list, and answers with an empty `allowlist` frame once the list is in effect.

The allowlist holds at most 1000 devices and 100 pairings. A list that is malformed or too long is not applied; the Cloud Relay answers with `error` `bad_allowlist`, and the message names the problem (for example `allowlist has 1200 devices; the limit is 1000`).

The allowlist turns away unknown devices early. It is not the trust boundary: the home still authenticates every device in the Noise handshake.

### `error`

Non-fatal. The socket stays open. `code` values:

| `code`              | Meaning                                                                                                       |
| ------------------- | ------------------------------------------------------------------------------------------------------------- |
| `bad_allowlist`     | the allowlist was not applied; see the message                                                                |
| `bad_push`          | a malformed `push` frame; the message names the field                                                         |
| `push_refused`      | the `push` frame's device is not on the allowlist                                                             |
| `push_no_token`     | the device has no push token registered                                                                       |
| `push_unconfigured` | this Cloud Relay has no credentials for the device's push service                                             |
| `push_too_large`    | the payload would be over the push service's 4096-byte limit; nothing was sent                                |
| `push_failed`       | the push service refused the notification or could not be reached; the message carries its status and reason |
| `unsupported_type`  | the Cloud Relay does not accept this frame type from this side; a newer client talking to an older Cloud Relay may see it |
| `text_frame`        | a text frame other than `ping`                                                                                |

## Push notifications

The home sends a paired phone a notification while the app is closed, such as "an agent is waiting". The home encrypts the content with a key only it and the device hold; the Cloud Relay forwards the ciphertext to the device's push service, the Apple Push Notification service (APNs) for an iPhone or Firebase Cloud Messaging (FCM) for Android, and the phone decrypts it. The Cloud Relay never sees the content, and the home does not know which push service a device uses.

### Registering a push token

A device on the home's allowlist registers its push token:

```
POST /v1/homes/{home_id}/push-token
content-type: application/json

{
  "device_sign_pub": "<key>",
  "platform": "apns",
  "environment": "sandbox",
  "token": "<lowercase hex APNs device token>",
  "sig": "<signature>"
}
```

`platform` is `apns` or `fcm`.

- `apns`: `environment` is `sandbox` or `production`, the APNs environment the app was built for. `token` is lowercase hex of 16 to 200 bytes; APNs tokens are 32 bytes today.
- `fcm`: there is no `environment`, and a body that has one is refused. `token` is the FCM registration token: 32 to 4096 characters from `A-Z a-z 0-9 - _ :`.

`sig` is the device's signature, with `device_sign_pub`'s key, over the UTF-8 bytes of:

```
attn-cloud/v1 push-token\n<home_id>\n<device_sign_pub>\n<service>\n<token>
```

where `<device_sign_pub>` is the same base64url string as in the body, and `<service>` is the `environment` for `apns` and `fcm` for `fcm`, so the signature covers the push service as well as the token.

Response `200`: `{}`. A device with no allowlist entry gets `403 device_not_allowed`, even inside a pairing window, so a phone registers after its pairing completes and the home has sent the allowlist that includes it.

The Cloud Relay keeps one token per device, on either platform, and replaces it on every registration, so a device registers again whenever its push service hands it a new token, and retries freely. A token is deleted when the allowlist drops its device, and when its push service reports it dead (below).

### `push`

The home sends a `push` frame with `conn_id` `0`:

```json
{ "device": "<device_sign_pub>", "ciphertext": "<base64url>", "collapse_id": "session-1" }
```

With optional `"silent": true` (default `false`; a non-boolean value gets `bad_push`):

```json
{ "device": "<device_sign_pub>", "ciphertext": "<base64url>", "collapse_id": "clear-1", "silent": true }
```

`ciphertext` is opaque, non-empty base64url without padding. `collapse_id` is 1 to 64 bytes; the phone shows only the newest notification with a given id. The device does not need to be connected.

When `silent` is omitted or `false`:

- For an `apns` token, the Cloud Relay sends APNs, in the environment the device registered, a notification with topic `codes.attn.mobile`, the `collapse_id` as its `apns-collapse-id`, and this payload:

```json
{"aps":{"alert":{"title":"attn","body":"An agent is waiting"},"mutable-content":1,"sound":"default"},"attn":"<ciphertext>"}
```

  The phone's extension replaces the alert with the decrypted content; the alert in the payload is what the phone shows when it cannot decrypt. The payload with the ciphertext must fit in APNs's 4096 bytes, which leaves 3985 characters of base64url: 2988 bytes of ciphertext.

- For an `fcm` token, the Cloud Relay sends FCM's HTTP v1 API, for the Firebase project its credentials name, a data message with Android priority `HIGH` and the `collapse_id` as its collapse key:

```json
{"message":{"token":"<token>","data":{"attn":"<ciphertext>"},"android":{"priority":"HIGH","collapse_key":"<collapse_id>"}}}
```

  The message has no notification part, so the app runs and shows the decrypted content itself, tagged with the collapse key, or "An agent is waiting" when it cannot decrypt. FCM counts the data's keys and values against its 4096 bytes, which leaves 4092 characters of base64url: 3069 bytes of ciphertext. A home that keeps its notes within APNs's 2988 bytes fits both.

When `silent` is `true` (only sent when `GET /v1/version` reports `"push_silent": true`):

- For an `apns` token, the Cloud Relay sends APNs with `apns-push-type: background`, `apns-priority: 5`, topic `codes.attn.mobile`, the `collapse_id` as its `apns-collapse-id`, and this payload:

```json
{"aps":{"content-available":1},"attn":"<ciphertext>"}
```

  The payload with the ciphertext must fit in APNs's 4096 bytes, which leaves 4055 characters of base64url: 3041 bytes of ciphertext.

- For an `fcm` token, the Cloud Relay sends the same data-only message with Android priority `NORMAL`:

```json
{"message":{"token":"<token>","data":{"attn":"<ciphertext>"},"android":{"priority":"NORMAL","collapse_key":"<collapse_id>"}}}
```

A delivered `push` gets no answer. A refused one gets an `error` frame naming the device: `bad_push`, `push_refused`, `push_no_token`, `push_unconfigured`, `push_too_large` or `push_failed`. The Cloud Relay also deletes the device's token, and later pushes get `push_no_token` until the device registers again, when APNs answers `410`, or `400` with the reason `BadDeviceToken` or `DeviceTokenNotForTopic`, and when FCM answers with the error code `UNREGISTERED` or `SENDER_ID_MISMATCH`.

## Heartbeats and presence

Either side may send the text frame `ping`. The Cloud Relay answers with the text frame `pong`.

The home must send `ping` at least every 20 seconds. The Cloud Relay treats a home as offline when neither a `pong` nor its authentication happened in the last 60 seconds. The Cloud Relay checks this whenever a device connects or sends `data`. A home found silent is closed with `4408`, and its devices get `presence` `0`. The Cloud Relay does not check at any other time, so a device that sends nothing learns of a silent home from its own heartbeat to the home, not from the Cloud Relay.

Devices learn presence:

- at connect, right after `ready`;
- `1` when a home authenticates;
- `0` when the home socket closes or is found silent;
- `0` in answer to `data` sent while the home is offline.

A Cloud Relay update drops busy sockets without a close frame. Both sides treat EOF without a close code as a normal reason to reconnect.

## Close codes

| Code | Side   | Meaning                                                                                                   |
| ---- | ------ | --------------------------------------------------------------------------------------------------------- |
| 4000 | device | the home closed this connection (`close` frame)                                                           |
| 4400 | either | malformed frame: shorter than 6 bytes, unsupported version, or a device's wrong `conn_id`                 |
| 4401 | either | authentication failed, or a frame came before `ready`                                                     |
| 4403 | device | the device is not on the allowlist and no pairing window is open, at connect or after an allowlist change, or its relay token is missing or matches no live pairing |
| 4408 | home   | no `ping` for 60 seconds                                                                                  |
| 4409 | home   | a newer home connection replaced this one                                                                 |
| 4410 | either | the Cloud Relay deleted itself after 180 days with no home; a home registers again, and a device retries        |

## Changes

The contract changes by addition. A new frame type or field is added to this document with the version that introduced it; existing frames keep their meaning. A breaking change raises the envelope version, and the Cloud Relay then serves both versions until no client speaks the old one. The one exception is `pairing_open_until`, the allowlist field that opened a window admitting any device with no token. It was removed from version 1 once every home sent `pairings`. A Cloud Relay ignores the field, so a home that still sends it can't pair a new phone until it updates.

Version 1 history, before the first deploy:

- A device that is not admitted gets its upgrade and then close `4403`, instead of HTTP `403 device_not_allowed`.

Additions to version 1:

- `GET /v1/version`.
- Push notifications: `POST /v1/homes/{home_id}/push-token`, the `push` frame (type 10), the `push_*` and `bad_push` error codes, and HTTP `403 device_not_allowed` for push token registration.
- HTTP `429 registration_limited` on `POST /v1/homes`.
- A Cloud Relay deletes itself after 180 days with no home connection, closing its sockets with `4410`.
- Relay tokens: `pairings` in the allowlist, and a 96-byte `auth` payload on a device socket.
- Push token platform `fcm`, delivered through Firebase Cloud Messaging.
- Optional `"silent": true` on the `push` frame (type 10) and optional `"push_silent": true` on `GET /v1/version`.
