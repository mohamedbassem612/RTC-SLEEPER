# RTC Sleeper Android — Rust

The Android UI, pairing protocol, validation and remote client are Rust. A small Java NativeActivity adapter provides Android Keystore encryption, browser sign-in and the embedded QR camera scanner. The official `libtailscale` Go library is embedded in the APK and Linux companion; a separate Tailscale application is not required.

## Setup

1. Follow the [Linux installation instructions](../README.md#install). The Linux `.run` file includes the companion and desktop app.

3. In the desktop app select **Settings → Private network → Sign in** (the same place offers **Sign out** to switch accounts). Authenticate in your browser with your Tailscale account; pairing codes are then under **Settings → Remote Control**.
4. Install the signed Android APK. Open RTC Sleeper, tap **Settings → Tailscale → Sign In** and use the **same tailnet**, then return to the app. Sign out is in Tailscale settings, **Forget Laptop** is under **My Devices**, and **Clear Saved Data** is under **Advanced**. **History** has its own bottom navigation tab. Each sleep records when it started, who caused it (the user, an agent, or the system outside RTC Sleeper), when it was meant to end and how it really ended.
5. On the desktop open **Settings → Remote Control**. The QR and **24-word pairing phrase** appear automatically once connected. On Android choose **Scan QR Code**, or enter/paste the phrase, then select **Pair Laptop**. Select the new phone in the desktop list and click **Allow selected**. Until approved, it cannot read status or send commands. Use the same QR/phrase to add another phone; each needs separate approval.

Use **Home → My Devices** or **Settings → My Devices** to add another laptop or switch between saved laptops. The list identifies each laptop by its Tailscale IP and port. Each laptop requires separate approval. Home, Schedule, and History follow the selected laptop, and the selection is restored after restarting the app. Each laptop has separate cached status, schedule form, history, and logs. Existing single-laptop pairings and saved data carry over on update. **Forget Laptop** removes the selected laptop and its saved data from the phone. **Clear Saved Data** clears only the selected laptop’s cache and form.

Tailscale enrollment and application pairing are separate. The QR/phrase authorizes this phone to control this laptop; it does not contain a Tailscale auth key or bypass network enrollment. Camera permission is requested only when scanning. Phrase entry works without a camera.

The desktop code is reusable, has no time limit and survives service restarts. **Show QR / pairing phrase** displays the existing code; **Regenerate pairing code** replaces it without disconnecting existing phones. Codes encode a version, Tailscale IPv4 address, port, 128-bit random secret, a non-expiring marker and checksum. The word encoding uses the BIP39 English vocabulary but is **not a cryptocurrency wallet mnemonic**. Each successful pairing issues a separate 256-bit device token; Android encrypts it using Android Keystore AES-GCM, and app backup is disabled. Existing Android 0.1.2 clients accept the new codes.

The desktop is the access authority. **Settings → Remote Control** lists paired devices with separate IDs and allowed/blocked states. Select a device and use **Allow selected** or **Block selected**; a blocked phone's existing token immediately stops working. **Remote access: OFF** rejects all remote requests, including new pairings, without logging the laptop out of Tailscale. Permissions and the global switch survive service restarts. These administration operations are available only through the laptop's private local control socket, not the mobile protocol.

**Revoke all paired phones** invalidates all device tokens on the laptop. Forgetting a laptop on the phone removes its local credential; revoke it on the laptop as well to invalidate server-side access.

## Controls

### Android interface

The Rust/egui interface uses an AMOLED black background, purple primary actions, rounded cards and bottom navigation for **Home**, **Schedule**, **History**, and **Settings**. Home distinguishes a reachable laptop, inferred scheduled sleep, and an unreachable laptop. Offline information carries its last-confirmed timestamp. Sleep Now opens the wake-time editor before asking for confirmation; Cancel Editing restores the previous selections without sending a remote command.

The header shows the current screen title. Before pairing, the bottom bar offers **Home** and **Settings**. Tap **Settings** again to return to its main page. Android Back dismisses the topmost confirmation, details panel, or Sleep Now sheet first. It discards an open schedule draft, returns from History or the Settings main page to Home, and sends the app to the background from Home. Within Settings, Back moves from Updates to About, from Add Laptop to My Devices, and from other sections to the Settings main page. The UI scales with the screen's shortest side in dp. **About** shows the installed version, public GitHub links, and **Updates**. The app applies Android's window insets to keep the title, navigation, and dialogs inside the usable area.

When the Linux companion reports a laptop battery, **Home** shows its percentage as four segments. A plug icon shows whether external power is connected, and a separate label indicates whether the battery is charging. Cached readings retain their last-reported time while the laptop is unreachable.

Screen transitions slide in the direction of navigation. **Sleep Now** opens a bottom sheet for selecting the wake time. **Continue** opens the confirmation dialog, and dismissing the sheet discards its draft. **Sleep Without Wake Time** requests ordinary suspend in about five seconds with no RTC wake. The laptop rejects this request if there is an existing schedule or if it detects an RTC alarm. Update the Linux companion and scheduler to use this option. **Set Schedule** opens the full schedule editor.

Schedule supports 12-hour sleep/wake fields, weekly repeat, pause/resume and removal. The Next Execution card displays the laptop's currently accepted cycle. The engine calculates a newly edited schedule only when it is submitted; Android does not guess the laptop's timezone. History groups actual sleep records by date and filters All, Success and Failed. An unfinished sleep is not counted as a confirmed success or failure. RTC conflicts remain actionable dashboard warnings and appear in activity logs rather than fabricated sleep records.

Warning actions only refresh status, open the scanner, open Tailscale settings, show local details, or fetch logs. Destructive local actions and remote changes require confirmation. Expected sleep does not generate an Offline warning, and a connection timeout never repeats a mutating command.

The following reference-design features have no existing backend implementation and are not offered as working settings: notifications, startup preferences, theme switching/dynamic colors, custom laptop names, and cancelling an in-flight connection request. Approval-pending and blocked devices share one existing server error, so the UI explains both possibilities without pretending to distinguish them. Remote approval, blocking and global access controls remain on the laptop.

**Pairing implementation discrepancy:** despite the reusable-code description above, this checkout's `remote/core/src/lib.rs` currently enforces a 900-second, single-use ticket, and its protocol/integration tests explicitly verify consumption and expiry. This UI change does not alter that protocol or device permissions. The invalid-code warning therefore says to generate a new code on the laptop, without promising a lifetime. The reusable-code contract and the Rust implementation still need a separate reconciliation.

### Remote operations

- Status, live RTC alarm and time until scheduled sleep.
- Sleep and wake times, Sleep Now, weekly repeat.
- Apply, Pause/Resume, Remove and activity logs.
- Mutating commands require an explicit confirmation. Sleep Now warns that it will suspend the laptop in about five seconds.
- There is no offline command queue and no automatic retry of a mutating action. Requests expire after 30 seconds, and duplicate request IDs are rejected during the replay window. Status polling resumes when the phone is online again.
- Remote commands use the existing validated C++ CLI/helper. The remote process runs as the desktop user, not root. An actor label such as `Android: RTC Sleeper Android` appears in engine logs alongside the OS UID.
- The phone cannot contact a laptop while it is suspended or offline. A previously armed RTC alarm still controls scheduled wake. This does not implement remote Wake-on-LAN or shutdown.

### Local Wi-Fi and Tailscale

After pairing, Android checks for a usable Wi-Fi connection. With Wi-Fi, it first tries the paired laptop locally using DNS-SD (`_rtc-sleeper._tcp`). A cached address gets up to 120 ms before discovery starts. The total local discovery and authentication budget is 500 ms before falling back to Tailscale. With cellular alone, Android skips discovery and starts the Tailscale path immediately. An unsuccessful discovery is cached briefly on the same Wi-Fi network. Reopening the app, changing networks, or manually refreshing triggers a new check.

The Linux companion advertises and listens on private or link-local IPv4 addresses using TCP 48189 and mDNS UDP 5353. Both devices need to be on the same local network for this route. The saved device token authenticates and encrypts the LAN connection with Noise. The laptop applies the same device approval, global remote-access switch, and replay protection on both routes. Pairing a new device still uses Tailscale, and existing approved pairings work after upgrading both apps. A failed LAN handshake can fall back to Tailscale, while a request already sent over either route is never automatically repeated. Tailscale remains encrypted and subject to the tailnet's access rules.

Home shows **Local Wi-Fi** or **Tailscale** after a verified response. Android requests status on launch, on return to the foreground, and when the network changes. It checks the saved Tailscale login while it comes online, without waiting for the regular status poll interval. The first automatic probe uses a short deadline, with longer retries when needed.

## Local build

Prerequisites: Rust 1.100.0, Go 1.27.4, JDK 21, Gradle 9.4.0, Android platform/build tools 36, and NDK 28.2.13676358. Set `ANDROID_HOME` to the Android SDK and add Rust, Go and Gradle to PATH.

```bash
rustup target add aarch64-linux-android x86_64-linux-android
sdkmanager 'platforms;android-36' 'build-tools;36.0.0' 'ndk;28.2.13676358'
bash scripts/build-android.sh debug
# APK: android/app/build/outputs/apk/debug/app-debug.apk

# Build the Linux companion:
bash scripts/build-tailnet.sh linux dist/remote
cargo build --manifest-path remote/Cargo.toml --release -p rtc-sleeper-remote
```

Release builds require `RTC_KEYSTORE` (path) and `RTC_KEYSTORE_PASSWORD`; alias is `rtc-sleeper`. Signing keys are not committed. `RTC_ANDROID_ABIS` can restrict a local build to `x86_64` or `arm64-v8a`. `RTC_GRADLE` can select a specific Gradle executable. The official libtailscale source is pinned to `dacde75057ff350e146505829beff446e6823966`; its BSD license is included in generated bundles. Android's `ConnectivityManager` supplies interface names, addresses, MTUs and default gateway through Rust to a registered `netmon` getter **before** tsnet startup. The snapshot refreshes during network/status polling and before remote requests; changes notify netmon. This avoids Android 11+ blocking Go's NETLINK_ROUTE access. Importing `androidbin` alone is insufficient: its interface fallback explicitly excludes Android CGO builds such as our shared library.

## Tests — never suspend the development machine

```bash
cargo test --locked --manifest-path remote/Cargo.toml --workspace
cargo build --locked --manifest-path remote/Cargo.toml -p rtc-sleeper-remote
python3 -m unittest discover -s tests -p test_remote.py -v
ctest --test-dir build --output-on-failure
```

The integration fixture launches `rtc-sleeper-remote serve --mock` bound only to `127.0.0.1:48188`, with isolated temporary state. Its backend simulates all actions and does not invoke the C++ power helper. Debug Android builds may access this fixture through the emulator-only address `10.0.2.2`; release builds reject that route and ignore debug pairing intent extras. Test fixtures are never enabled by the installed production service.

To inspect the Android UI in a configured emulator:

```bash
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
adb shell am start -n com.mohamedbassem.rtcsleeper/.MainActivity
```

Real off-network encrypted connectivity requires enrolling both nodes with a live Tailscale account and testing on separate networks. Local unit/emulator tests cannot replace that check.

Android sandbox regression (run on an online API 30+ emulator):

```bash
RTC_ANDROID_ABIS=x86_64 bash scripts/build-android.sh debug
android/gradlew -p android :app:assembleDebugAndroidTest
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
adb install -r android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
adb shell am instrument -w com.mohamedbassem.rtcsleeper.test/androidx.test.runner.AndroidJUnitRunner
```

`NetworkStartupTest` launches the real embedded node in the app UID, checks the public Android network snapshot, rejects any startup error and waits for `NeedsLogin` or `Running`. It verifies that returning to the foreground refreshes a read-only loopback laptop while an older poll is still in flight. Its LAN fixture publishes an emulator-only DNS-SD service and checks secure discovery and cached reconnection when Wi-Fi is connected. On a cellular-only emulator the fixture checks that there is no discovery wait.

The startup test also exercises a real tsnet dial with a short deadline while unenrolled, then a debug-only loopback laptop which replies `idle`, stops replying, and recovers. It checks that the UI keeps the last confirmed status and recovers on a later read-only poll. The fixture never sends power commands. Tailscale RPCs use one absolute deadline for connect and response, up to 12 seconds. LAN discovery has a separate budget before an RPC is attempted. Go tests verify cancellation of an unavailable dial and timeout of a silent peer. Reopening the app restores tsnet credentials instead of forcing interactive login; if login becomes necessary, the sign-in option remains visible after application pairing.

The complete 0.1.6 Android startup/deadline/loss/recovery regression passed locally on API 30 (`OK (1 test)`, 17.734 seconds). Android's `EAGAIN` read timeout may be reported as `Try again (os error 11)`; the UI translates it into an actionable connection timeout message rather than exposing the raw OS wording.

For 0.1.4 this regression passed locally on the Android 11/API 30 AOSP x86_64 emulator (`OK (1 test)`). Both ARM64 and x86_64 signed release binaries also built and the APK signature verified. The earlier API 29 smoke test did not cover Android 11's NETLINK_ROUTE restriction; the new instrumentation test explicitly requires API 30+.

### Local validation for Android 0.1.2

- Rust pairing/validation/authorization tests and the isolated loopback integration test passed; existing C++ engine/interface tests passed.
- Built a signed universal release APK for arm64-v8a and x86_64, passed release lint and verified its APK signature.
- On the Android 10/API 29 x86_64 emulator: launched the embedded Tailscale node, paired with the mock laptop, applied a simulated schedule, paused/removed it and displayed logs. Pairing survived an app restart using encrypted Android Keystore storage.
- Opened the native phrase-entry dialog, granted camera permission and displayed the live emulator camera scanner. QR payload decoding is covered by the Rust test; scanning a physical laptop screen with a phone remains a device check.
- No real suspend, shutdown or RTC-alarm modification was used for these tests. Live enrollment and separate-network connectivity still require the account setup above.

## GitHub releases

**Settings → About → Updates → Check for Updates** checks the public GitHub release list. Signed release builds also check on launch, with a 12-hour interval between successful automatic checks. A newer stable `android-vMAJOR.MINOR.PATCH` release with `app-release.apk` offers its release notes and an in-app download. GitHub supplies the APK's SHA-256 digest and size. Interrupted downloads remain in private app storage and can be resumed from Updates. The app verifies the checksum, application ID, version and signing certificate before opening Android's installer. Android may ask you to allow installation from RTC Sleeper, and the installer asks you to confirm. Debug builds can check for releases manually.

`Android Rust build and release` runs Rust and mock-integration tests, builds arm64/x86-64 native code, embeds Tailscale, signs a universal APK and uploads artifacts. An `android-v*` tag publishes an Android-specific GitHub Release plus the Linux companion. Release signing uses repository secrets `RTC_ANDROID_KEYSTORE` and `RTC_ANDROID_KEYSTORE_PASSWORD`. Fork pull requests build a debug APK without release secrets.

Before tagging an Android release, set `versionName` to the version in the tag and increase `versionCode` in `android/app/build.gradle`.

The mobile app is a separate component; the original Python release remains on `python-version`, and the C++ desktop code remains on `main`.
