# Android on Tailcat

The phone no longer uses Tailscale. There is no account, sign-in or browser step. A laptop
is reached through its Tailcat address, which is carried only inside the pairing QR link.

* **Pairing** takes the QR link `rtcsleeper://pair/...` only. The 24-word phrase does not
  contain the Tailcat address and is rejected. In the app use **Scan QR Code**, or
  **Alternative Methods → Enter QR Link** and paste the link, then **Pair Laptop**.
  Get the link on the laptop with `rtc-sleeper-remote pair` (the `uri` field).
* The phone keeps one persisted Tailcat client identity (in the app's private storage) and
  one client per laptop. The laptop binds each pairing to that identity.
* The local Wi-Fi fast path (token-authenticated) is unchanged.
* Phones paired with the Tailscale version have no Tailcat address and are dropped on
  update: pair again.
* `libtailcat.so` replaces `libtailscale.so` in the APK:
  `RTC_ANDROID_ABIS=x86_64 scripts/build-android.sh debug` (add `arm64-v8a` for phones).

## Test without sleeping (emulator or phone)

1. Laptop: `rtc-sleeper-remote serve --dry-run`
2. Laptop: `rtc-sleeper-remote pair` and copy the `uri` value.
3. Debug build only: `adb shell am start -n com.mohamedbassem.rtcsleeper/.MainActivity --es demo_pair '<uri>'`
   puts the link in the pairing box (an emulator has no camera). Tap **Pair Laptop**.
4. Laptop: `rtc-sleeper-remote devices`, then `rtc-sleeper-remote allow <id>`.
5. Laptop: `rtc-sleeper-remote simulate-sleep --wake-in 60`. The phone shows the laptop
   sleeping with the wake time, then awake when it passes. Nothing suspends.
See `DRY-RUN.md`.
