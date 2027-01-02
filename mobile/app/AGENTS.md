# Phone app (`mobile/app/`)

Native phone app (`codes.attn.mobile` on both platforms: on iOS the TestFlight
app that replaced the earlier Capacitor app in place; on Android the Firebase
app). Platform-free code lives in `../core`.

## Platform traps and invariants

- Android push needs gitignored `google-services.json` here (secret
  `firebase/attn-google-services-json`) so `pnpm run prebuild` reads it.
- Push opens a sealed note without JS: Android in FCM's messaging service, iOS
  in the NotificationService extension (`plugins/withNotificationService.cjs`,
  claiming the app's Keychain group). Both look up the key in `attn-keychain`'s
  `push-keys` entry, which `src/Phone.ts` writes from `welcome` and prunes on
  unpair.
- The share sheet (`share-extension/`, `plugins/withShareExtension.cjs`) is a
  process of its own with about 120 MB and no React Native. Its Swift UI runs
  `share-extension/link.ts` in JavaScriptCore, which has no Web API but those in
  `globals.ts`. `core/src/share.ts` orders the agents, sends and resumes. It
  shares only the app's Keychain group, where `src/Phone.ts` keeps
  `share-pairings` and `share-recent` for it. Prebuild bundles its script, so
  run `pnpm run prebuild --platform ios` after a change to it.
- A new app extension needs its App ID registered by hand in Apple's developer
  portal before its first TestFlight upload, or every upload fails at signing.
- Expo's permissions manager is not configured here, so `attn-push` requests
  `POST_NOTIFICATIONS` through React Native's `PermissionAwareActivity`.
- The app installs Expo modules without Expo's JS (`installedModule` in
  `src/native.ts`). On Android, `installModules()` alone never posts Expo's
  create event; `NativeUnimoduleProxy.getConstants()` must run or Expo queues
  lifecycle events and skips `OnCreate`.
- Android notification taps open `attn-push`'s `TapActivity`, which holds the
  tap until JS listens or takes it with `launchTap`. Taps sent to `MainActivity`
  are dropped when Android recreates a killed activity before React Native has a
  context.
- A notification tap reaches JS with only the fields that `tapInfo`
  (`AttnPushModule.swift`) and `Tap` (`AttnPushModule.kt`) in
  `modules/attn-push` list, and the iOS extension must copy each one into
  `userInfo`. A field missing from one of them is dropped without an error.
- iOS takes a reply field's placeholder from the notification's category, which
  the app registers at launch, so it cannot name the chat. Android sets it for
  each notification.
- Core and app must share one copy of `effect` and `@noble/*`: `metro.config.ts`,
  `tsconfig.json` `paths` (extensionless so Vite's release pre-bundle loads
  them), and `vitest.config.ts` keep them deduped.
- Hermes lacks `Array.prototype.toSorted` and `crypto.getRandomValues`/`randomUUID`;
  `src/main.ts` installs polyfills first. Any new core API Hermes lacks fails
  only on device (`undefined is not a function`), never in vitest.
- Effect UI matches unkeyed siblings by position, so a node that appears before
  a text field remounts the field and closes its keyboard. Give the siblings of a
  field a `.key(…)`, as `src/chat/ChatScreen.ts` does. Sibling components always
  need their own `key`, or the render fails.
- Tests are Plays on `src/world.ts` with a fake `Phone`. Compared to native,
  `world.ts` runs mount work and attaches `os`, fires `animationEnd` after
  actions (use `pressMidSlide` to inspect the sliding-out screen), and restricts
  locators to the top mounted screen.
- `android.minSdkVersion` is 33 (`plugins/withMinSdk.cjs`) because Android's
  platform `XDH` KeyAgreement starts at API 33.
- iOS requires Xcode newer than 26.3 (under 26.3 / Swift 6.2, `expo-modules-jsi`
  fails Swift's data-race check on `slot`); set `DEVELOPER_DIR` if `xcode-select`
  points at an older Xcode.
- CocoaPods under Ruby 4 fails `pod install` with `Unicode Normalization not
appropriate for ASCII-8BIT` unless `LANG=en_US.UTF-8`.
- `react-native-webview` hosted via `Native.defineView` lacks React `<WebView>`
  wiring: Android delivers messages through one global callable JS module
  (`RNCWebViewMessagingModule`, where a second registration silently steals the
  first's messages) and lets navigations through unless answered; iOS delivers
  `topMessage` but holds every navigation silently until
  `RNCWebViewModule.shouldStartLoadWithLockIdentifier(true, lockIdentifier)`.
  `src/webViewMessages.ts` centralizes both, and each WebView kind needs its own
  `Native.defineView` tag.
- `attn-tile-view` builds `native/crates/attn-tile-mobile` via
  `modules/attn-tile-view/build-library.sh` during pod/Gradle builds (needs
  rustup in `~/.cargo/bin`; first build per target takes 2–4 min). On Android a
  `SurfaceView` ignores React Native clipping, so the view crops the surface to
  its clipping ancestors and hides it when empty (an empty crop clips nothing).
- `ATTN_TILE_PROOF=1` bundles only `src/TileProof.ts`; run `pnpm run tile-proof`
  before an Android build that flips it so Gradle does not reuse the cached bundle.
- Android's `play-services-code-scanner` 16.1.0 reports system back as `INTERNAL`
  failure instead of cancel, so `attn-scanner` treats `INTERNAL` as cancel.
- On iOS, `attn-keychain` keeps `device-keys` under service `codes.attn.mobile`
  in default Keychain group `$(AppIdentifierPrefix)<bundle id>` (Capacitor
  location; moving it loses phone identity on upgrade), and pairings stay in
  `UserDefaults` (`CapacitorStorage.pairings`) for rollback compatibility;
  `getPairings` merges any legacy Keychain copy and `setPairings` clears it.
- iOS WebKit turns a double tap into `dblclick` only when `document` has a
  `dblclick` listener (`web/terminal/terminal.ts`); a listener on the terminal
  element alone never fires.
- `patches/` adds `beside` to the kit's `StackSlide.slide`, which stands a wide
  window's list at the left of what it opens, and works around five Effect UI
  preview bugs (drop each once upstream ships it). Three are invisible to the
  test host: `RCTVirtualText` zero-rect hits on inline links, missing `text`
  prop echo preventing iOS multiline growth, and unblurred removed inputs
  leaving the keyboard stuck open. The fourth is `VirtualList` leaving a
  followed end when the content or the viewport changes size; it now leaves only
  when a person scrolls up, which `Chat.play.test.ts` covers. On Android a view
  command runs before the layout of its own frame, so every scroll to the end
  waits a frame. The fifth is a page of the stack that is replaced before its
  slide begins: nothing moves, `animationEnd` never fires, and every covered
  page stays drawn. It now goes at once, which `Bots.play.test.ts` covers.
  It also adds `pages` to `StackSlide.slide`, which stands pages over the tab bar
  and lets `src/motion.ts` choose how one gives way to the next, and
  `Keyboard.onChangeAtRest`, which holds a keyboard change until the pages have
  stopped, so that a leaving page keeps its layout.
- A render that React Native has not drawn yet is replaced by the next one. So a
  page's motion must stay the same in every render until it ends, or the page
  starts from elsewhere.
- On Android, a button that starts disabled and draws no background has no native
  view, and loses its name and role when it is enabled. Give it
  `accessible`, as `src/chat/Composer.ts` does.
- When words are put before the caret of a text field, iOS keeps the caret but
  scrolls to where it was. `showCaret` in `src/chat/Composer.ts` scrolls to it
  after the field has grown; the test host cannot show this.
- Gradle does not track `node_modules`, so it reuses the cached bundle after a
  patch changes. Run `./gradlew :app:createBundleReleaseJsAndAssets --rerun` first.
- `src/monospace.ios.ts` names Menlo because iOS has no `monospace` family and
  silently draws the text font instead.
- `attn-turn` moves its children natively, so motion costs no JS frames: `spins`
  and `angle` turn them, `hops` lets them hop one after the other, and
  `breathes` fades the view up and down. It stands still off screen and with
  reduced motion. Its Android view overrides `onLayout`
  with nothing: an `ExpoView` is a `LinearLayout`, which would lay out again the
  children that React Native has placed.
- iOS draws nothing for a text view that is thousands of rows tall.
  `textBlocks` in `src/longText.ts` cuts a file's text into views it can draw.
- The app is portrait on an iPhone, except while `attn-files` plays a video:
  `PlayerOrientation` in `modules/attn-files` then allows landscape. An iPad
  turns freely; the same class allows it, whatever `Info.plist` says.
- Columns follow the window's width, never the device: `columnsIn` in
  `src/columns.ts`. In a test, `w.window(width)` sets it, because the test host
  lays nothing out.
- `attn-window` adds the height of an iPad window's buttons to the safe area of
  every screen. A `Modal` has a safe area of its own without them, so keep its
  buttons at the right.
- `attn-rounded-text` draws the rounded background behind inline code, which React
  Native text cannot. It rests on React Native's text effects, whose API is
  marked unstable: check inline code on both phones after a React Native upgrade.
  Android registers the effect; iOS never draws effects, so `roundedBackdrop`
  draws behind the paragraph inside it. Android needs that backdrop too: a text
  view with `WRAP_CONTENT` size rules drops its layout when its text changes but
  its size does not, and React Native then skips every effect, underlines and
  strikes too. `textBlock` in `src/Markdown.ts` adds it. An effect's props
  need a single key, because React Native compares them as JSON with no fixed key
  order and splits one run into several when they differ.
- A view inside text, such as the mark before a mention (`src/mentions.ts`), has
  three traps that only a phone shows. Expo reads `collapsableChildren` the wrong
  way round, so without `collapsableChildren: false` an Expo view that holds the
  text crashes Android (`Unable to add a view into a non-ViewGroup`). iOS takes a
  paragraph's line height from its first character, so a zero-width space goes
  before the view. iOS raises text to the middle of its line height but not the
  view, so `textRaise` adds that distance.
- On Android a native parent other than React Native's own clips its children, and
  React Native drops a view that only lays out. Give a view that draws over the app
  `collapsable: false`, as `src/ReferenceOverlay.ts` does, or the shadows of its
  children are cut off.
- TalkBack ignores a request for focus while a finger is down, and
  `accessibilityViewIsModal` is for iOS only. To bring it to what opens on a hold,
  hide the rest with `importantForAccessibility`, as `src/App.ts` does, on a view
  that is `collapsable: false`. Without that, React Native adds the native view at
  that moment and moves everything into it, and an open `Modal` closes and opens again.
  `adb shell input` skips TalkBack; `adb emu event mouse` reaches it.
- `pnpm run icons` redraws the role, chat and seed icons from `web/icons.ts` and the
  desktop's `icon.rs`, and runs only on macOS.

## Running locally

- Android APK (`arm64-v8a` for phone, `x86_64` for emulator; JS errors appear in
  `adb logcat` under `ReactNativeJS`; pass `webviewDebuggingEnabled: true` for
  CDP on release WebViews):

  ```sh
  pnpm run prebuild
  cd android && ANDROID_HOME=~/Android/Sdk ./gradlew assembleRelease -PreactNativeArchitectures=x86_64
  adb install -r app/build/outputs/apk/release/app-release.apk
  ```

- iOS Simulator (ad-hoc signing is required or Simulator Keychain fails with `-34018`):

  ```sh
  xcodebuild -workspace attn.xcworkspace -scheme attn -configuration Release -sdk iphonesimulator -derivedDataPath build CODE_SIGN_IDENTITY=- CODE_SIGN_STYLE=Manual
  ```

- Headless driving scripts: `scripts/ios-simulator/drive --help` and
  `scripts/android-emulator/drive --help`. Pairings accepts pasted codes (see
  [Phones](../../.agents/skills/drive-attn/features/phones.md)).

## TestFlight

`scripts/testflight.sh` (run by `.github/workflows/testflight.yml`) builds and
uploads for team `VMGP8G85TK`.

- **Secrets:** `testflight` GitHub Environment (`main` only) holds `ASC_API_KEY`,
  `ASC_KEY_ID`, `ASC_ISSUER_ID` (team Admin key, distinct from APNs), and
  `DISCORD_WEBHOOK`. Locally on macOS, `testflight.sh` falls back to `secret get`
  (`apple/asc-api-key`, `apple/asc-key-id`, `apple/asc-issuer-id`).
- **Public logs:** failed runs upload `prebuild.log`, `archive.log`, and
  `upload.log` for 14 days; pass API key flags only to the export step so they
  never reach a log.
- **Build numbers:** `ATTN_IOS_BUILD_NUMBER` (UTC timestamp) goes through
  `app.config.ts` into both `Info.plist` files (`xcodebuild`
  `CURRENT_PROJECT_VERSION` reaches neither). Version stays `1.0` so builds keep
  counting up from the Capacitor app.
- **Ad-hoc archive signing:** archive signs ad hoc to keep entitlements and only
  export signs with cloud certificates; automatic signing on ephemeral runners
  hits Apple's development-certificate cap.
- **Export compliance:** `ITSAppUsesNonExemptEncryption: false` in `app.json`
  matches App Store Connect's recorded answer for ML-KEM-768 + CryptoKit
  (standard algorithms, non-French store, build 20261207.163238). Proprietary
  crypto or the French store would invalidate it.
- **Runner:** `testflight.yml` pins `macos-26` + Xcode 26.6 via `DEVELOPER_DIR`.
  Ad-hoc archive fails locally under Xcode 26.3/26.6 ("requires a provisioning
  profile"); test archive changes on `macos-26`.
- **Dropped builds:** when GitHub has no `macos-26` machine, it drops the upload
  job. The jobs API then says `cancelled`, but `needs.upload.result` holds
  `abandoned`, a word that GitHub's docs leave out.
  `scripts/testflight-retry.sh` then starts the workflow again, and the workflow
  alerts Discord when it gives up.
- **App record:** `codes.attn.mobile`, `codes.attn.mobile.NotificationService`
  and `codes.attn.mobile.Share`. `409 Upload limit reached` clears after 24 h.

## App Distribution

`scripts/app-distribution.sh` distributes Android builds to Firebase project
`attn-f9e46` group `phones` (pass `--help` for required env vars).

- **Secrets:** `app-distribution` GitHub Environment maps `GOOGLE_SERVICES_JSON`
  (`firebase/attn-google-services-json`), `ANDROID_UPLOAD_KEYSTORE`
  (`android/attn-upload-keystore`, base64), `ANDROID_UPLOAD_KEYSTORE_PASSWORD`
  (`android/attn-upload-keystore-password`), `FIREBASE_SERVICE_ACCOUNT`
  (`firebase/attn-fcm-service-account`), and `DISCORD_WEBHOOK`
  (`discord/attn-delivery-webhook`).
- **Upload key:** alias `attn-upload`, SHA-256
  `4C:69:96:BA:64:FA:F7:3D:A9:37:D7:CF:74:BF:40:5E:43:2B:22:86:90:08:84:FE:4B:94:E5:A9:8B:50:93:2B`.
  Changing it forces every phone to uninstall and re-pair; local debug builds
  cannot upgrade an App Distribution install.
