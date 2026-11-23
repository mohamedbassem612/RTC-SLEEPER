# RTC Sleeper Android — Rust

The Android UI, pairing protocol, validation and remote client are Rust. A small Java NativeActivity adapter provides Android Keystore encryption, browser sign-in and the embedded QR camera scanner. The official `libtailscale` Go library is embedded in the APK and Linux companion; a separate Tailscale application is not required.

## Setup

1. Install the C++ desktop application from current `main` (see the main README).
2. Install the remote companion as the desktop user, without sudo:

   ```bash
   # From source, after building both prerequisites:
   bash scripts/install-remote.sh
   # From the companion release archive:
   bash scripts/install-remote.sh ./rtc-sleeper-remote ./libtailscale.so
   ```

3. In the desktop app select **Settings → Private network → Sign in** (the same place offers **Sign out** to switch accounts). Authenticate in your browser with your Tailscale account; pairing codes are then under **Settings → Remote Control**.
4. On the laptop open **Settings → Remote Control → Phone Sign-in setup**. Complete the one-time OAuth setup below and save its client ID, client secret and device tags there. The laptop then creates short-lived device enrollment keys automatically; do not put an administrative secret into a QR or enter it on the phone.
5. Install the matching Android APK. Choose **Scan QR Code**, or **Alternative Methods → Enter Pairing Phrase** and paste **all** words from the laptop. Android automatically signs in to Tailscale and pairs, without asking for an email or opening a browser. Pasting into the inline editor instead requires **Pair Laptop**. Select the new phone in the desktop list and click **Allow selected**. Until approved, it cannot read status or send commands. Generate a new code for each additional phone.

The network enrollment and app authorization steps remain distinct internally, but the new QR/phrase drives both. It contains a short-lived, single-use Tailscale **node auth key** and the application pairing ticket. It never contains an OAuth client secret or API access token. Camera permission is requested only when scanning; phrase entry works without a camera. The sign-in phrase is longer than 24 words because it also carries network enrollment data. QR and phrase encode exactly the same data, with version, bounds, checksum and canonical padding checks.

This checkout enforces 15-minute, single-use pairing tickets. An unused code and its device enrollment key survive service restarts until expiry; displaying it again does not mint another key. **Regenerate pairing code** replaces the application ticket and revokes the prior unused Tailscale key before issuing another. It preserves approved phone sessions. Each successful pairing issues a separate 256-bit device token; Android encrypts it using Android Keystore AES-GCM, and app backup is disabled. The word encoding uses the BIP39 English vocabulary but is **not a cryptocurrency wallet mnemonic**. New `rtcsleeper://connect/` codes require the matching updated Android client. Legacy `rtcsleeper://pair/` and 24-word codes remain supported for phones already enrolled in the same tailnet.

### One-time automatic phone sign-in setup

Signing in the laptop enrolls that node; it does **not** grant the application authority to create keys for other devices. An authorized tailnet administrator must create an [OAuth client](https://tailscale.com/docs/features/oauth-clients) with **write** access to `auth_keys` and an allowed device tag, for example `tag:rtc-phone`. Configure tag ownership and grant that tag access to this laptop on **TCP 48187** in the tailnet policy. OAuth client enrollment creates **tag-owned** devices, so user-only rules (including `autogroup:self`) may not permit these connections. No policy rules are changed automatically by RTC Sleeper.

Save the OAuth client ID, client secret and tag in the laptop's **Phone Sign-in setup** dialog. Only the local Unix control socket exposes these configuration operations. The secret travels to the companion over stdin rather than process arguments. Settings and the currently unused device key are stored with mode `0600` under the companion's private config directory. The configuration binds to the laptop's current tailnet; changing accounts requires configuring it again. Only non-secret configuration summaries are returned by `rtc-sleeper-remote provisioning`.

The laptop obtains a temporary OAuth access token and asks Tailscale for a non-reusable, non-ephemeral auth key with at most the pairing ticket's remaining 15-minute lifetime. Requests use HTTPS, reject redirects, have bounded response sizes and timeouts, and never automatically retry key creation. Error responses are not copied into logs or dialogs because they can echo credentials. Creation permission does not automatically approve the phone's application access. After a successful app pairing, background cleanup revokes any still-unused enrollment key without delaying the session response; if cleanup fails, a non-secret warning is logged and the key expires normally.

The new keys are **not pre-approved**. If Tailscale device approval is enabled for your tailnet, approve the phone in the Tailscale admin console **on the laptop**, then retry pairing. No email sign-in is required on the phone. Android restores an existing identity before attempting enrollment and submits a new auth key only once per attempt. If the phone is already connected to a different tailnet, sign out in its Tailscale settings before scanning; an existing account is never silently replaced.

Disabling remote access, revoking phones or removing phone sign-in authorization also attempts to revoke the unused enrollment key. Local access revocation takes effect even if the Tailscale API is unavailable; the dialog reports when online key revocation failed. Such a key still expires within 15 minutes and cannot bypass local application approval. Already registered Tailscale nodes are not deleted by app revocation; manage those separately in Tailscale. Signing out the laptop clears local phone sign-in authorization as well as application sessions. Removing only phone sign-in authorization preserves existing phone sessions.

Without this one-time configuration, the desktop offers legacy pairing codes and explains that the phone needs separate Tailscale enrollment. There is no public bootstrap listener, relay or cloud service added by RTC Sleeper.

The desktop is the access authority. **Settings → Remote Control** lists paired devices with separate IDs and allowed/blocked states. Select a device and use **Allow selected** or **Block selected**; a blocked phone's existing token immediately stops working. **Remote access: OFF** rejects all remote requests, including new pairings, without logging the laptop out of Tailscale. Permissions and the global switch survive service restarts. These administration operations are available only through the laptop's private local control socket, not the mobile protocol.

**Revoke all paired phones** invalidates all device tokens on the laptop. Forgetting a laptop on the phone removes its local credential; revoke it on the laptop as well to invalidate server-side access.

## Controls

### Android interface

The Rust/egui interface uses an AMOLED black background, purple primary actions, rounded cards and bottom navigation for **Home**, **Schedule**, **History**, and **Settings**. Home distinguishes a reachable laptop, inferred scheduled sleep, and an unreachable laptop. Offline information carries its last-confirmed timestamp. Sleep Now opens the wake-time editor before asking for confirmation; Cancel Editing restores the previous selections without sending a remote command.

Schedule supports 12-hour sleep/wake fields, weekly repeat, pause/resume and removal. The Next Execution card displays the laptop's currently accepted cycle. The engine calculates a newly edited schedule only when it is submitted; Android does not guess the laptop's timezone. History groups actual sleep records by date and filters All, Success and Failed. An unfinished sleep is not counted as a confirmed success or failure. RTC conflicts remain actionable dashboard warnings and appear in activity logs rather than fabricated sleep records.

Warning actions only refresh status, open the scanner, open Tailscale settings, show local details, or fetch logs. Destructive local actions and remote changes require confirmation. Expected sleep does not generate an Offline warning, and a connection timeout never repeats a mutating command.

The following reference-design features have no existing backend implementation and are not offered as working settings: notifications, startup preferences, theme switching/dynamic colors, custom laptop names, and cancelling an in-flight connection request. Approval-pending and blocked devices share one existing server error, so the UI explains both possibilities without pretending to distinguish them. Remote approval, blocking and global access controls remain on the laptop.

**Pairing implementation discrepancy:** the repository's agent instructions describe reusable, non-expiring application pairing codes, but this checkout already enforced 900-second, single-use tickets before phone sign-in was added. This change retains that existing validation and consumption policy; it does not silently convert old codes or approve devices. The reusable-code contract remains a separate reconciliation. Device enrollment keys introduced here are deliberately short-lived and single-use.

### Remote operations

- Status, live RTC alarm and time until scheduled sleep.
- Sleep and wake times, Sleep Now, weekly repeat.
- Apply, Pause/Resume, Remove and activity logs.
- Mutating commands require an explicit confirmation. Sleep Now warns that it will suspend the laptop in about five seconds.
- There is no offline command queue and no automatic retry of a mutating action. Requests expire after 30 seconds, and duplicate request IDs are rejected during the replay window. Status polling resumes when the phone is online again.
- Remote commands use the existing validated C++ CLI/helper. The remote process runs as the desktop user, not root. An actor label such as `Android: RTC Sleeper Android` appears in engine logs alongside the OS UID.
- The phone cannot contact a laptop while it is suspended or offline. A previously armed RTC alarm still controls scheduled wake. This does not implement remote Wake-on-LAN or shutdown.

The production listener is inside the embedded tailnet, not a public/LAN TCP port. Tailnet access rules still apply. The Tailscale network supplies end-to-end encrypted transport; no public HTTP endpoint or Funnel is enabled. Tailscale coordination/relay services remain a dependency. Neither Internet availability nor firmware wake behavior is guaranteed by the application.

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

The phone sign-in integration fixture supplies fake OAuth credentials to this isolated mock, verifies private persistence across a service restart, decodes the sign-in code, strips its enrollment key as Android does, and checks that application access remains blocked until laptop approval. The mock never contacts the Tailscale API. Rust tests use a separate loopback-only fake OAuth/API server to check single-use key creation, and test the phone's restore/enroll state machine without real power commands. Live Tailscale enrollment still needs a configured OAuth client and a physical/network connectivity check.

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

`NetworkStartupTest` launches the real embedded node in the app UID, checks the public Android network snapshot, rejects any startup error and waits for `NeedsLogin` or `Running`. It does not enroll an account or send any scheduler request. CI runs this test on Android 11 before publishing APKs; only the release APK is attached to tagged releases.

Starting with 0.1.6, the same test also exercises a real tsnet dial with a short deadline while unenrolled, then a debug-only loopback laptop which replies `idle`, stops replying, and recovers. It checks that the UI stops being busy after a timeout, keeps the last confirmed status and recovers on a later read-only poll. The fixture never sends power commands. Production RPCs have one 12-second absolute deadline covering connect and response; there is no automatic retry of mutating actions. Go tests additionally verify cancellation of an unavailable dial and timeout of a silent peer. Reopening the app restores tsnet credentials instead of forcing interactive login; if login becomes necessary, the sign-in option remains visible after application pairing.

The complete 0.1.6 Android startup/deadline/loss/recovery regression passed locally on API 30 (`OK (1 test)`, 17.734 seconds). Android's `EAGAIN` read timeout may be reported as `Try again (os error 11)`; the UI translates it into an actionable connection timeout message rather than exposing the raw OS wording.

For 0.1.4 this regression passed locally on the Android 11/API 30 AOSP x86_64 emulator (`OK (1 test)`). Both ARM64 and x86_64 signed release binaries also built and the APK signature verified. The earlier API 29 smoke test did not cover Android 11's NETLINK_ROUTE restriction; the new instrumentation test explicitly requires API 30+.

### Local validation for Android 0.1.2

- Rust pairing/validation/authorization tests and the isolated loopback integration test passed; existing C++ engine/interface tests passed.
- Built a signed universal release APK for arm64-v8a and x86_64, passed release lint and verified its APK signature.
- On the Android 10/API 29 x86_64 emulator: launched the embedded Tailscale node, paired with the mock laptop, applied a simulated schedule, paused/removed it and displayed logs. Pairing survived an app restart using encrypted Android Keystore storage.
- Opened the native phrase-entry dialog, granted camera permission and displayed the live emulator camera scanner. QR payload decoding is covered by the Rust test; scanning a physical laptop screen with a phone remains a device check.
- No real suspend, shutdown or RTC-alarm modification was used for these tests. Live enrollment and separate-network connectivity still require the account setup above.

## GitHub releases

`Android Rust build and release` runs Rust and mock-integration tests, builds arm64/x86-64 native code, embeds Tailscale, signs a universal APK and uploads artifacts. An `android-v*` tag publishes an Android-specific GitHub Release plus the Linux companion. Release signing uses repository secrets `RTC_ANDROID_KEYSTORE` and `RTC_ANDROID_KEYSTORE_PASSWORD`. Fork pull requests build a debug APK without release secrets.

The mobile app is a separate component; the original Python release remains on `python-version`, and the C++ desktop code remains on `main`.
