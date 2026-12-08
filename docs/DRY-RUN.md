# Dry-run: test the whole path without sleeping

`serve --dry-run` runs the real service with the real Tailcat transport and a simulated
laptop. The phone pairs, connects, asks for a sleep and shows the sleep state exactly as it
would in normal use, but nothing on the machine suspends: no scheduler is started, no RTC
alarm is armed and no privileged helper is invoked.

The mode is explicit and cannot be switched on by anything else:

* It is a flag on the service: `rtc-sleeper-remote serve --dry-run`. It is refused together
  with `--mock`, and it never changes the port or the session store.
* It is a separate command for the sleep itself: `rtc-sleeper-remote simulate-sleep`.
  The service answers that command only when it is running with `--dry-run`; against a
  normal service it fails with `simulate-sleep is only available with serve --dry-run`.
* The state it produces carries `"dry_run": true`, and the service prints a banner on
  start, so a test state can never be mistaken for a real one.

## Run the test

```bash
# Terminal 1: the service, real transport, simulated sleep.
rtc-sleeper-remote serve --dry-run

# Terminal 2: produce one sleep that ends in two minutes (default 120 s, 1-3600 allowed).
rtc-sleeper-remote simulate-sleep
rtc-sleeper-remote simulate-sleep --wake-in 30
```

On the phone, open the laptop as usual. Before the wake time the laptop reads `sleeping`
with the wake time shown; after it, `idle` with the sleep closed as an alarm wake in the
history. Tapping Sleep Now on the phone is answered from memory the same way.

## What is simulated and what is not

| | Real | Simulated |
| --- | --- | --- |
| Tailcat node, pairing, tokens, authorization | yes | |
| Phone request and status protocol | yes | |
| Laptop state, wake time, history | | yes |
| `sleep-scheduler`, RTC alarm, `systemctl suspend` | | never invoked |

A scheduled sleep (a future `sleep_time`/`wake_time`) is not simulated: it is refused with a
message pointing at `simulate-sleep`, so the test never pretends to have armed an alarm it
did not arm. Nothing is written to the session store or any other file, and the simulated
sleep is gone when the service stops.

For extra safety, if the engine were ever invoked in this mode the companion appends
`--dry-run` to the `sleep-scheduler` arguments. The engine's option parser rejects unknown
options, so that call cannot suspend the machine either.
