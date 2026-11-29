#include "window.h"

#include <QAbstractNativeEventFilter>
#include <QApplication>
#include <QDir>
#include <QLockFile>
#include <QMessageBox>
#include <QStandardPaths>
#include <QTimer>
#include <chrono>
#include <future>
#include <memory>
#include <mutex>
#include <utility>

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <powrprof.h>

namespace Sleeper {
namespace {
[[noreturn]] void powerError(const QString &action, DWORD error) {
    fail(action + QString(" (Windows error %1).").arg(error));
}

void requireWakeTimers() {
    if (!IsPwrSuspendAllowed())
        fail("Windows reports that sleep is unavailable.");

    SYSTEM_POWER_STATUS supply{};
    if (!GetSystemPowerStatus(&supply) || supply.ACLineStatus == 255)
        fail("Cannot determine whether the computer is using battery or AC power.");

    GUID *scheme = nullptr;
    DWORD error = PowerGetActiveScheme(nullptr, &scheme);
    if (error != ERROR_SUCCESS)
        powerError("Cannot read the active power plan", error);
    const auto releaseScheme = [](GUID *value) { LocalFree(value); };
    std::unique_ptr<GUID, decltype(releaseScheme)> selected(scheme, releaseScheme);

    // Sleep subgroup and Allow wake timers setting from the Windows power schema.
    static constexpr GUID sleep{
        0x238c9fa8, 0x0aad, 0x41ed, {0x83, 0xf4, 0x97, 0xbe, 0x24, 0x2c, 0x8f, 0x20}};
    static constexpr GUID wakeTimers{
        0xbd3b718a, 0x0680, 0x4d9d, {0x8a, 0xb2, 0xe1, 0xd2, 0xb4, 0xac, 0x80, 0x6d}};
    DWORD setting = 0;
    auto readIndex = supply.ACLineStatus == 1 ? PowerReadACValueIndex : PowerReadDCValueIndex;
    error = readIndex(nullptr, selected.get(), &sleep, &wakeTimers, &setting);
    if (error != ERROR_SUCCESS)
        powerError("Cannot read the Allow wake timers setting", error);
    if (setting != 1)
        fail("Enable Allow wake timers for the current power source in Windows Power Options.");
}

class WindowsHost final : public Host {
    HANDLE timer_ = nullptr;
    Alarm stamp_;

  public:
    ~WindowsHost() override {
        if (timer_)
            CloseHandle(timer_);
    }

    Alarm alarm() const override {
        // The handle is private to this process. Keep its deadline after it fires so the
        // engine can close the cycle on resume and cancel the timer by ownership.
        return stamp_;
    }

    void arm(qint64 stamp) override {
        requireWakeTimers();
        HANDLE timer = CreateWaitableTimerW(nullptr, TRUE, nullptr);
        if (!timer)
            powerError("Cannot create the wake timer", GetLastError());

        // A positive NT timestamp is an absolute UTC FILETIME.
        LARGE_INTEGER due{};
        due.QuadPart = (stamp + 11644473600LL) * 10000000LL;
        SetLastError(ERROR_SUCCESS);
        const bool armed = SetWaitableTimer(timer, &due, 0, nullptr, nullptr, TRUE);
        const auto error = GetLastError();
        if (!armed || error == ERROR_NOT_SUPPORTED) {
            CloseHandle(timer);
            powerError("Cannot register the wake timer", error);
        }
        if (timer_)
            CloseHandle(timer_);
        timer_ = timer;
        stamp_ = stamp;
    }

    void clear() override {
        if (timer_ && !CancelWaitableTimer(timer_))
            powerError("Cannot cancel the wake timer", GetLastError());
        if (timer_)
            CloseHandle(timer_);
        timer_ = nullptr;
        stamp_.reset();
    }

    void suspend() override {
        requireWakeTimers();
        if (!timer_ || WaitForSingleObject(timer_, 0) != WAIT_TIMEOUT)
            fail("The Windows wake timer is no longer pending.");

        HANDLE token = nullptr;
        if (!OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &token))
            powerError("Cannot open the process token", GetLastError());
        const auto releaseToken = [](void *handle) { CloseHandle(handle); };
        std::unique_ptr<void, decltype(releaseToken)> processToken(token, releaseToken);
        TOKEN_PRIVILEGES desired{};
        desired.PrivilegeCount = 1;
        desired.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if (!LookupPrivilegeValueW(nullptr, L"SeShutdownPrivilege", &desired.Privileges[0].Luid))
            powerError("Cannot look up the sleep privilege", GetLastError());
        TOKEN_PRIVILEGES previous{};
        DWORD previousSize = 0;
        const auto adjusted = AdjustTokenPrivileges(token, FALSE, &desired, sizeof(previous),
                                                    &previous, &previousSize);
        const auto privilegeError = GetLastError();
        if (!adjusted || privilegeError != ERROR_SUCCESS)
            powerError("This Windows account cannot put the computer to sleep", privilegeError);

        const auto suspended = SetSuspendState(FALSE, FALSE, FALSE);
        const auto suspendError = GetLastError();
        AdjustTokenPrivileges(token, FALSE, &previous, 0, nullptr, nullptr);
        if (!suspended)
            powerError("Windows could not enter sleep", suspendError);
    }
};

class WindowsClient final : public Client {
    WindowsHost host_;
    Engine engine_;
    std::mutex mutex_;

  public:
    explicit WindowsClient(const QString &root) : engine_(root, host_) {
        engine_.startup(true);
    }

    QJsonObject status() override {
        std::lock_guard<std::mutex> guard(mutex_);
        auto state = engine_.state();
        state["actual_alarm"] = jsonAlarm(host_.alarm());
        state["engine_running"] = true;
        return state;
    }

    QJsonObject request(QString op, QJsonObject payload, QJsonObject actor) override {
        std::lock_guard<std::mutex> guard(mutex_);
        return engine_.control({{"op", op}, {"payload", payload}, {"actor", actor}}, -1);
    }

    void tick(bool resumed) {
        std::lock_guard<std::mutex> guard(mutex_);
        if (resumed)
            engine_.resumed();
        else
            engine_.tick();
    }
};

class PowerEvents final : public QAbstractNativeEventFilter {
    HWND window_;

  public:
    bool resumed = false;

    explicit PowerEvents(WId window) : window_(reinterpret_cast<HWND>(window)) {}

    bool nativeEventFilter(const QByteArray &, void *message, qintptr *) override {
        const auto *event = static_cast<MSG *>(message);
        if (event->hwnd == window_ && event->message == WM_POWERBROADCAST &&
            event->wParam == PBT_APMRESUMEAUTOMATIC)
            resumed = true;
        return false;
    }
};
} // namespace
} // namespace Sleeper

int main(int argc, char **argv) {
    using namespace Sleeper;
    QApplication app(argc, argv);
    app.setApplicationName("RTC Sleeper");
    app.setOrganizationName("RTCSleeper");
    app.setApplicationVersion("2.0.1");

    try {
        const auto root = QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation);
        if (root.isEmpty() || !QDir().mkpath(root))
            fail("Cannot create the Windows scheduler data directory.");
        QLockFile instance(root + "/instance.lock");
        instance.setStaleLockTime(0);
        if (!instance.tryLock())
            fail("RTC Sleeper is already open, or the scheduler data directory cannot be locked.");

        WindowsClient client(root);
        Window window(client);
        PowerEvents power(window.winId());
        app.installNativeEventFilter(&power);
        std::future<void> task;
        QTimer timer;
        QObject::connect(&timer, &QTimer::timeout, &app, [&] {
            if (task.valid()) {
                if (task.wait_for(std::chrono::seconds(0)) != std::future_status::ready)
                    return;
                try {
                    task.get();
                } catch (const std::exception &e) {
                    qWarning("%s", e.what());
                }
            }
            const bool resumed = std::exchange(power.resumed, false);
            task = std::async(std::launch::async, [&client, resumed] { client.tick(resumed); });
        });
        timer.start(1000);
        window.show();
        const int result = app.exec();
        app.removeNativeEventFilter(&power);
        return result;
    } catch (const std::exception &e) {
        QMessageBox::critical(nullptr, "RTC Sleeper", QString::fromUtf8(e.what()));
        return 1;
    }
}
