package com.mohamedbassem.rtcsleeper;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.IpPrefix;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;

/** Android Wi-Fi detection and DNS-SD lookup. Rust authenticates every discovered endpoint. */
final class LanDiscovery {
    private static final String SERVICE_TYPE = "_rtc-sleeper._tcp";
    private static final int MAX_SERVICES = 12;
    private static final long DISCOVERY_WINDOW_MILLIS = 500;
    private final ConnectivityManager networks;
    private final NsdManager nsd;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable changed;
    private final Runnable refreshTopology = this::refreshTopology;
    private Watcher defaultWatcher;
    private Watcher wifiWatcher;
    private boolean foreground;
    private String topology;
    private volatile Discovery discovery;
    // Older Android releases support just one pending NSD resolution per client.
    private boolean resolving;

    LanDiscovery(Context context, Runnable changed) {
        networks = context.getSystemService(ConnectivityManager.class);
        nsd = context.getSystemService(NsdManager.class);
        this.changed = changed;
    }

    void resume() {
        foreground = true;
        topology = topology();
        changed.run();
        try {
            Watcher watcher = new Watcher();
            networks.registerDefaultNetworkCallback(watcher, main);
            defaultWatcher = watcher;
        } catch (RuntimeException ignored) {}
        try {
            Watcher watcher = new Watcher();
            NetworkRequest request = new NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI).build();
            networks.registerNetworkCallback(request, watcher, main);
            wifiWatcher = watcher;
        } catch (RuntimeException ignored) {}
    }

    void pause() {
        foreground = false;
        main.removeCallbacks(refreshTopology);
        if (defaultWatcher != null) networks.unregisterNetworkCallback(defaultWatcher);
        if (wifiWatcher != null) networks.unregisterNetworkCallback(wifiWatcher);
        defaultWatcher = null;
        wifiWatcher = null;
        discardDiscovery();
    }

    String wifiHandle() {
        Network wifi = wifi();
        return wifi == null ? "" : Long.toUnsignedString(wifi.getNetworkHandle());
    }

    void start(String handle) {
        main.post(() -> {
            Network wifi = wifi();
            if (!foreground || nsd == null || wifi == null
                || !Long.toUnsignedString(wifi.getNetworkHandle()).equals(handle)) return;
            Discovery current = discovery;
            if (current != null && current.handle.equals(handle) && current.active) return;
            discardDiscovery();
            Discovery next = new Discovery(wifi, handle);
            discovery = next;
            try {
                if (Build.VERSION.SDK_INT >= 33) {
                    nsd.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, wifi, main::post, next);
                } else {
                    nsd.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, next);
                }
                main.postDelayed(() -> stop(next), DISCOVERY_WINDOW_MILLIS);
            } catch (RuntimeException ignored) {
                next.active = false;
            }
        });
    }

    String endpoints(String handle) {
        Discovery current = discovery;
        return current != null && current.handle.equals(handle) ? current.endpoints : "";
    }

    private void stop(Discovery current) {
        if (!current.active) return;
        current.active = false;
        try {
            nsd.stopServiceDiscovery(current);
        } catch (RuntimeException ignored) {}
    }

    private void discardDiscovery() {
        Discovery current = discovery;
        discovery = null;
        if (current != null) stop(current);
    }

    private Network wifi() {
        Network active = networks.getActiveNetwork();
        if (usableWifi(active)) return active;
        // Wi-Fi can be connected to a router while cellular is Android's internet route.
        for (Network network : networks.getAllNetworks()) {
            if (usableWifi(network)) return network;
        }
        return null;
    }

    private boolean usableWifi(Network network) {
        if (network == null) return false;
        NetworkCapabilities caps = networks.getNetworkCapabilities(network);
        if (caps == null || !caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
            || caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) return false;
        LinkProperties link = networks.getLinkProperties(network);
        return link != null && link.getLinkAddresses().stream()
            .anyMatch(address -> address.getPrefixLength() > 0 && localIpv4(address.getAddress()));
    }

    private static boolean localIpv4(InetAddress address) {
        return address instanceof Inet4Address && (address.isSiteLocalAddress() || address.isLinkLocalAddress());
    }

    private String topology() {
        Network active = networks.getActiveNetwork();
        Network wifi = wifi();
        LinkProperties activeLink = active == null ? null : networks.getLinkProperties(active);
        LinkProperties wifiLink = wifi == null ? null : networks.getLinkProperties(wifi);
        return active + "/" + signature(activeLink) + "/" + wifi + "/" + signature(wifiLink);
    }

    private static String signature(LinkProperties link) {
        if (link == null) return "";
        List<String> addresses = new ArrayList<>();
        link.getLinkAddresses().forEach(address -> addresses.add(address.toString()));
        link.getRoutes().stream().filter(route -> route.isDefaultRoute())
            .forEach(route -> addresses.add(route.toString()));
        Collections.sort(addresses);
        return link.getInterfaceName() + addresses;
    }

    private void refreshTopology() {
        if (!foreground) return;
        String next = topology();
        if (!next.equals(topology)) {
            topology = next;
            discardDiscovery();
            changed.run();
        }
    }

    private final class Watcher extends ConnectivityManager.NetworkCallback {
        @Override public void onAvailable(Network network) { schedule(); }
        @Override public void onLost(Network network) { schedule(); }
        @Override public void onLinkPropertiesChanged(Network network, LinkProperties link) { schedule(); }

        private void schedule() {
            if (foreground) {
                main.removeCallbacks(refreshTopology);
                main.postDelayed(refreshTopology, 80);
            }
        }
    }

    private final class Discovery implements NsdManager.DiscoveryListener {
        final Network wifi;
        final String handle;
        final ArrayDeque<NsdServiceInfo> pending = new ArrayDeque<>();
        final Set<String> seen = new HashSet<>();
        final Set<String> addresses = new LinkedHashSet<>();
        volatile String endpoints = "";
        boolean active = true;

        Discovery(Network wifi, String handle) {
            this.wifi = wifi;
            this.handle = handle;
        }

        @Override public void onDiscoveryStarted(String type) {}
        @Override public void onDiscoveryStopped(String type) {}
        @Override public void onStartDiscoveryFailed(String type, int code) { main.post(() -> stop(this)); }
        @Override public void onStopDiscoveryFailed(String type, int code) {}
        @Override public void onServiceLost(NsdServiceInfo service) {}

        @Override public void onServiceFound(NsdServiceInfo service) {
            main.post(() -> {
                if (discovery != this || !active || seen.size() >= MAX_SERVICES
                    || !seen.add(service.getServiceName())) return;
                pending.addLast(service);
                resolveNext();
            });
        }

        void add(NsdServiceInfo service) {
            if (discovery != this || !active || service.getPort() <= 0) return;
            if (Build.VERSION.SDK_INT >= 33 && service.getNetwork() != null
                && !wifi.equals(service.getNetwork())) return;
            LinkProperties link = networks.getLinkProperties(wifi);
            if (link == null) return;
            List<InetAddress> hosts = Build.VERSION.SDK_INT >= 34
                ? service.getHostAddresses() : Collections.singletonList(service.getHost());
            for (InetAddress host : hosts) {
                if (localIpv4(host) && link.getLinkAddresses().stream().anyMatch(address ->
                    address.getAddress() instanceof Inet4Address && address.getPrefixLength() > 0
                    && new IpPrefix(address.getAddress(), address.getPrefixLength()).contains(host))) {
                    addresses.add(host.getHostAddress() + ":" + service.getPort());
                }
            }
            endpoints = String.join(",", addresses);
        }
    }

    private void resolveNext() {
        Discovery current = discovery;
        if (resolving || current == null || !current.active || current.pending.isEmpty()) return;
        resolving = true;
        NsdManager.ResolveListener listener = new NsdManager.ResolveListener() {
            @Override public void onServiceResolved(NsdServiceInfo service) { done(service); }
            @Override public void onResolveFailed(NsdServiceInfo service, int code) { done(null); }

            private void done(NsdServiceInfo result) {
                main.post(() -> {
                    if (result != null) current.add(result);
                    resolving = false;
                    resolveNext();
                });
            }
        };
        NsdServiceInfo service = current.pending.removeFirst();
        try {
            nsd.resolveService(service, listener);
        } catch (RuntimeException ignored) {
            resolving = false;
            resolveNext();
        }
    }
}
