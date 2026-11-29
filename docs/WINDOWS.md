# RTC Sleeper on Windows

The initial Windows x64 build provides the English and Arabic Qt desktop interface,
local sleep and wake schedules, Sleep Now with a wake time, weekday repeat,
pause/resume, removal, and activity logs. The CLI and Android remote control are
Linux features.

## Run the portable build

Extract the complete `rtc-sleeper-windows-x64.zip` from the **Windows portable
build** GitHub Actions workflow and open `sleep-scheduler.exe`. Keep its DLLs and
`platforms` folder alongside the executable. The MSVC build uses the Microsoft
Visual C++ 2015–2022 x64 runtime.

Keep the application open for the schedule to run. Closing it releases its wake
timer. When you reopen the app, an interrupted schedule is paused. **Resume**
calculates the next future sleep and wake times. State and logs are saved under
the current user's local application data.

Enable **Allow wake timers** for the current power source in Windows Power
Options. The app checks the active power plan before creating a wake timer and
again before requesting sleep. It also requires an account with the Windows
**Shut down the system** privilege. The app requests sleep via `SetSuspendState`
and uses a private Windows waitable timer for wake. A registered timer does not
prove the computer will wake. Test on hardware that supports S3 sleep, including
on battery if you intend to use it that way. Modern Standby wake is unverified.
[Microsoft wake timer documentation](https://learn.microsoft.com/en-us/windows/win32/power/system-wake-up-events)

## Build on Windows

Use Qt 6.8.3 for MSVC x64, Visual Studio 2022 with Desktop development with C++,
and CMake. In PowerShell with the Qt kit path available:

```powershell
cmake -S . -B build-windows -G "Visual Studio 17 2022" -A x64 -DCMAKE_PREFIX_PATH=C:/Qt/6.8.3/msvc2022_64
cmake --build build-windows --config Release
ctest --test-dir build-windows -C Release --output-on-failure
cmake --install build-windows --config Release --prefix dist/RTC-Sleeper
```

The tests use fake hardware. A real-device check should use a short schedule and
verify sleep, timed wake, manual early wake, and rollover to the next selected
day. `powercfg /a` reports the available sleep states.
