The phone app's native file module can now pick photos, take pictures, choose arbitrary files, paste images from the clipboard, normalize pictures for chats and asks, read staged uploads in base64 slices, and clean them up without new OS permissions on Android or iOS photo-library permissions.

No screen calls these methods yet; the next slice (`s-wcrf85`) wires them into the Chat composer and Ask screen alongside the chunked uploader in `mobile/core`.

### How picking and normalization work

Every native picker copies chosen items into `<cache>/attn-files/uploads/`, enforces the 50 MiB cap, normalizes raster images according to the caller's mode (`chat` or `ask`), and returns local metadata and a `file://` URI so the UI can preview immediately while streaming 192 KiB base64 chunks to the home daemon.

```mermaid
flowchart LR
  subgraph Sources["OS pickers (zero new permissions)"]
    Photos["Photo library (PHPicker / ACTION_PICK_IMAGES)"]
    Camera["Camera (UIImagePickerController / ACTION_IMAGE_CAPTURE)"]
    Files["Files (UIDocumentPicker / ACTION_OPEN_DOCUMENT)"]
    Clip["Clipboard on tap (UIPasteboard / ClipboardManager)"]
  end

  Sources --> Stage["Stage in <cache>/attn-files/uploads/ (<= 50 MiB)"]
  Stage --> Check{"Raster image?"}
  Check -->|"PNG/JPEG/WebP/GIF within bounds"| Keep["Keep original bytes & reset mtime"]
  Check -->|"HEIC/TIFF/BMP, rotated, >2048 px, or >4 MiB (chat)"| Convert["Decode upright (ImageIO / ImageDecoder + mil.nga:tiff) & encode JPEG"]
  Check -->|"SVG, PDF, or unsupported TIFF from Files"| File["Keep original file (isImage: false)"]
  Convert --> Read["readUploadChunk (192 KiB base64) -> removeUpload / prune"]
  Keep --> Read
  File --> Read
```

### Platform boundaries and trade-offs

- **Zero Android camera permission:** Android delegates camera capture to the system camera app via `MediaStore.ACTION_IMAGE_CAPTURE` and the existing `SavedFiles` `FileProvider`, keeping `android.permission.CAMERA` out of the merged manifest. iOS broadens `NSCameraUsageDescription` to mention both pairing codes and attached photos.
- **Android TIFF fallback:** Android 15's `ImageDecoder` and `BitmapFactory` cannot decode baseline TIFFs. The Android module falls back to `mil.nga:tiff:3.0.0` (a 60 KB pure JVM JAR, 16 KB page-size safe) for uncompressed, LZW, Deflate, PackBits, Predictor=2, alpha, and EXIF-oriented TIFFs. Variants the codec does not support (such as CCITT Group 4 fax scans) are preserved untouched with `isImage: false` when chosen through Files, while photo-only sources reject unreadable pictures cleanly.
- **Staging lifetime across pairing changes:** `Saved.prune` keeps `<cache>/attn-files/uploads/` independent of pairing folders and expires staged uploads only by cutoff modification time. iOS resets modification time to staging time on pass-through moves so picking an older document does not lose it on the next foreground prune.
- **iOS sheet dismissal safety:** Opening a picker while a React Native modal sheet or previous picker is still dismissing waits for the dismissal transition before presenting, and clears the active-picker lock on the main actor before settling the JS promise.

### Measured staging and chunk-read cost

Measured on headless iOS 26.5 Simulator (`iPhone 17 Pro`) and Android 15 emulator (`API 35`, `arm64-v8a`) across real fixtures (`generate-fixtures.swift` on `s-w75cnp`):

| Case | iOS output & time | Android output & time |
|---|---|---|
| Normal PNG (`1200×900`, 21.7 KB, `chat`) | 21.7 KB PNG lossless, 3.7 ms | 21.7 KB PNG lossless, 17.8 ms |
| Heavy PNG (`1600×1200`, 4.81 MB, `chat`) | 1.25 MB JPEG, 119 ms | 649 KB JPEG, 68 ms |
| 12 MP EXIF-6 HEIC (`4032×3024`, 6.33 MB, `chat`) | 1.19 MB JPEG (`1536×2048` upright), 919 ms | 719 KB JPEG (`1536×2048` upright), 569 ms |
| LZW TIFF (`800×600`, `chat`, via Files) | JPEG (`800×600`), ImageIO | 5.0 KB JPEG (`800×600`), `mil.nga:tiff`, 284 ms |
| 3 MiB PDF (`report.pdf`, 16×192 KiB reads) | 2.7 ms stage, 13.6 ms chunk reads | 50.8 ms stage, 77.4 ms chunk reads |

UI screenshots of the attached chat composer and ask screen will land with `s-wcrf85` once the pickers are wired into the screens.
