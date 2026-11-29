# RTC-SLEEPER — Android Warnings & Errors Specification

> **Platform:** Android  
> **UI standard:** Material Design 3 · AMOLED Black  
> **Language:** English for all user-facing text  
> **Scope:** Warning, error, information, and confirmation states in the Android app.

## 1. Warning & Error States

| ID | State | Severity | User-facing message | Suggested action |
|---|---|---|---|---|
| W01 | RTC Conflict | Error | Another process changed the RTC wake alarm. Scheduled sleep is blocked. | View Details |
| W02 | Scheduler Stopped | Error | The scheduler service is not running. Your schedule cannot execute. | View Details |
| W03 | RTC Verification Failed | Error | Could not verify the hardware wake alarm. | View Details |
| W04 | Sleep Failed | Error | The laptop failed to enter sleep mode. Check the system logs. | View Logs |
| W05 | Wake Overdue | Warning | The scheduled wake time has passed, but the laptop is still unreachable. | Retry Connection |
| W06 | Laptop Offline | Warning | Can't reach your laptop. Showing the last confirmed status. | Retry Connection |
| W07 | Tailscale Disconnected | Warning | Private network unavailable. Reconnect to control your laptop. | Reconnect |
| W08 | Connection Timeout | Warning | The connection timed out. Check laptop status before sending another command. | Refresh Status |
| W09 | Awaiting Approval | Info | This phone needs approval from the laptop before it can connect. | Show Instructions |
| W10 | Remote Access Disabled | Error | Remote access is disabled on your laptop. | View Details |
| W11 | Device Blocked | Error | This phone is not authorized to control the laptop. | View Details |
| W12 | Invalid Pairing Code | Warning | The pairing code is invalid or expired. Generate a new one on your laptop. | Scan Again |
| W13 | Wake Time Unknown | Warning | No confirmed wake time is available for this sleep session. | View Details |

**Implementation note:** The message text and actions above are proposed UI copy. Some underlying states are already represented in the current code; this table does **not** mean every warning has a dedicated screen or action implemented yet.

## 2. Confirmation Dialogs

These are **confirmation prompts**, not system faults.

| ID | Action | Title | Message | Confirm button | Cancel button |
|---|---|---|---|---|---|
| C01 | Sleep Now | Sleep Now? | Your laptop will enter sleep mode in approximately 5 seconds. Continue? | Sleep Now | Cancel |
| C02 | Pause Schedule | Pause Schedule? | Pausing the schedule will also cancel its scheduled RTC wake alarm. | Pause | Cancel |
| C03 | Remove Schedule | Remove Schedule? | Remove the current schedule and its associated wake alarm? | Remove | Cancel |
| C04 | Forget Laptop | Forget Laptop? | Remove this laptop from your phone? Access on the laptop must be revoked separately. | Forget | Cancel |
| C05 | Clear Data | Clear Saved Data? | Delete locally saved schedules, history, and logs? | Clear Data | Cancel |

Use a Material Design 3 confirmation dialog for irreversible or potentially disruptive actions. Do not perform the action before confirmation.

## 3. Material Design 3 Presentation

### Severity levels

| Severity | Purpose | Recommended treatment |
|---|---|---|
| Info | Explanations, expected setup states | Informational card or inline message |
| Warning | Recoverable problems that need attention | Warning icon with text and a relevant action |
| Error | Failed or blocked operations | Prominent error card, details, and an appropriate recovery action |

- **Theme:** True black (`#000000`) background; high-contrast text.
- **Color is not enough:** Pair every severity color with an icon and clear text.
- **Avoid alert fatigue:** Show a persistent dashboard card only when an issue is actionable or prevents expected operation.
- **Details:** Put technical explanations in an expandable details view or activity logs.
- **Buttons:** Only offer actions that Android can really execute; otherwise direct users to the laptop.

### Suggested examples

**RTC Conflict — Error**

> Another process changed the RTC wake alarm. Scheduled sleep is blocked.  
> **Action:** View Details

**Laptop Offline — Warning**

> Can't reach your laptop. Showing the last confirmed status.  
> **Action:** Retry Connection

**Sleep Failed — Error**

> The laptop failed to enter sleep mode. Check the system logs.  
> **Action:** View Logs

## 4. Behavioral Rules

1. **Sleeping (Offline) is not automatically a warning.** An expected suspend disconnects the laptop from the phone. Display the scheduled wake and last confirmed connection, without asserting live status.
2. **Schedule Paused is not an error.** Show it as a neutral state.
3. **Wake Overdue does not prove wake failure.** The laptop might have woken without reconnecting. Describe only the observed fact that it is still unreachable.
4. **Do not automatically repeat mutating commands after a timeout.** The phone may not know if the command completed. Let users check status before deciding to retry.
5. **Device approval and blocking are managed on Desktop.** The Android UI can explain what to do on the laptop, but should not display functional management controls it does not support.
6. **Show stale data as stale.** When displaying a cached schedule, include the last confirmed update timestamp.
7. **Do not show an immediate 'Sleep Failed' just because the connection drops.** Connection loss is expected when suspend succeeds. Use confirmed history or diagnostic results before claiming failure.
8. **Keep technical details in logs/history.** The dashboard should prioritize the current state, next sleep/wake time, and the next practical step.

## 5. Code Mapping & Verification Notes

| Related feature | Existing code |
|---|---|
| Scheduler stopped and RTC conflicts | [`src/client.cpp`](https://github.com/mohamedbassem612/RTC-SLEEPER/blob/main/src/client.cpp) |
| RTC verification and failed sleep events | [`src/engine.cpp`](https://github.com/mohamedbassem612/RTC-SLEEPER/blob/main/src/engine.cpp) |
| Expected sleeping, unreachable state, and overdue wake | [`remote/core/src/presence.rs`](https://github.com/mohamedbassem612/RTC-SLEEPER/blob/main/remote/core/src/presence.rs) |
| Pairing, approvals, device authorization, and input validation | [`remote/core/src/lib.rs`](https://github.com/mohamedbassem612/RTC-SLEEPER/blob/main/remote/core/src/lib.rs) |
| Android UI error display and confirmation flow | [`remote/android/src/app.rs`](https://github.com/mohamedbassem612/RTC-SLEEPER/blob/main/remote/android/src/app.rs) |
| Supported Android behavior and limitations | [`docs/ANDROID.md`](https://github.com/mohamedbassem612/RTC-SLEEPER/blob/main/docs/ANDROID.md) |

### Documentation discrepancy to resolve

The reviewed `remote/core/src/lib.rs` sets the pairing code lifetime to **900 seconds (15 minutes)** and uses it once, while `docs/ANDROID.md` describes a reusable, non-expiring pairing code. **Verify the target version and reconcile code/documentation before finalizing W12's wording.**

---

**Design intent:** Communicate accurately what the phone knows, distinguish expected suspend-related disconnection from actual failures, and never imply remote actions are possible while the laptop is unreachable.
