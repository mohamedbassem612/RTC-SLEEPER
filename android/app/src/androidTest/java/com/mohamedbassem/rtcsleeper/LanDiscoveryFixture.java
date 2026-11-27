package com.mohamedbassem.rtcsleeper;

import android.net.ConnectivityManager;
import android.net.Network;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.os.Build;
import android.util.Log;
import java.util.Arrays;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import org.json.JSONObject;
import static org.junit.Assert.*;

final class LanDiscoveryFixture {
    static void verify(MainActivity activity) throws Exception {
        if (!"ranchu".equals(Build.HARDWARE)) return;
        String handle = activity.wifiNetworkHandle();
        if (handle.isEmpty()) {
            JSONObject timing = new JSONObject(activity.nativeLocalWifiTest(""));
            assertFalse(timing.toString(), timing.has("error"));
            assertTrue(timing.toString(), timing.getLong("bypass_ms") < 250);
            Log.i("RtcLanTest", timing.toString());
            return;
        }
        ConnectivityManager connectivity = activity.getSystemService(ConnectivityManager.class);
        Network wifi = Arrays.stream(connectivity.getAllNetworks())
            .filter(network -> Long.toUnsignedString(network.getNetworkHandle()).equals(handle))
            .findFirst().orElseThrow(AssertionError::new);
        boolean wifiFixture = connectivity.getLinkProperties(wifi).getLinkAddresses().stream()
            .anyMatch(link -> "10.0.2.16".equals(link.getAddress().getHostAddress()));
        if (!wifiFixture) return;

        NsdManager manager = activity.getSystemService(NsdManager.class);
        CountDownLatch registration = new CountDownLatch(1);
        AtomicBoolean registered = new AtomicBoolean();
        NsdManager.RegistrationListener listener = new NsdManager.RegistrationListener() {
            @Override public void onServiceRegistered(NsdServiceInfo info) {
                registered.set(true);
                registration.countDown();
            }
            @Override public void onRegistrationFailed(NsdServiceInfo info, int code) { registration.countDown(); }
            @Override public void onServiceUnregistered(NsdServiceInfo info) {}
            @Override public void onUnregistrationFailed(NsdServiceInfo info, int code) {}
        };
        NsdServiceInfo service = new NsdServiceInfo();
        service.setServiceName("RTC Sleeper instrumentation");
        service.setServiceType("_rtc-sleeper._tcp");
        service.setPort(48189);
        manager.registerService(service, NsdManager.PROTOCOL_DNS_SD, listener);
        try {
            assertTrue("The emulator DNS-SD service must register", registration.await(5, TimeUnit.SECONDS) && registered.get());
            JSONObject timing = new JSONObject(activity.nativeLocalWifiTest("10.0.2.16"));
            assertFalse(timing.toString(), timing.has("error"));
            assertTrue(timing.toString(), timing.getLong("discovery_ms") <= 550);
            assertTrue(timing.toString(), timing.getLong("cached_ms") <= 170);
            assertTrue(timing.toString(), timing.getLong("miss_ms") <= 600);
            Log.i("RtcLanTest", timing.toString());
        } finally {
            manager.unregisterService(listener);
        }
    }
}
