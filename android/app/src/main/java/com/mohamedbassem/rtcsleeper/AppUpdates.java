package com.mohamedbassem.rtcsleeper;

import android.app.AlertDialog;
import android.app.ProgressDialog;
import android.content.ClipData;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;
import androidx.core.content.FileProvider;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.HashSet;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

final class AppUpdates {
    private static final String REPO = "mohamedbassem612/RTC-SLEEPER";
    private static final String RELEASES = "https://api.github.com/repos/" + REPO + "/releases?per_page=100";
    private static final String APK_NAME = "app-release.apk";
    private static final String TAG_PREFIX = "android-v";
    private static final Pattern VERSION = Pattern.compile("(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)");
    private static final long CHECK_INTERVAL = 12 * 60 * 60 * 1000L;
    private static final long MAX_APK_BYTES = 128 * 1024 * 1024L;
    private static final int MAX_RELEASE_BYTES = 5 * 1024 * 1024;
    private static final ExecutorService WORKER = Executors.newSingleThreadExecutor();

    record Release(String tag, String notes, String url, String digest, long size) {
        String version() { return tag.substring(TAG_PREFIX.length()); }
    }

    private final MainActivity activity;
    private final SharedPreferences preferences;
    private final File directory;
    private boolean resumed;
    private boolean checkedOnLaunch;
    private boolean busy;
    private AlertDialog dialog;
    private File pendingInstaller;

    AppUpdates(MainActivity activity) {
        this.activity = activity;
        preferences = activity.getSharedPreferences("app_updates", 0);
        directory = new File(activity.getFilesDir(), "updates");
    }

    void resume() {
        resumed = true;
        if (pendingInstaller != null) {
            File apk = pendingInstaller;
            pendingInstaller = null;
            if (activity.getPackageManager().canRequestPackageInstalls()) launchInstaller(apk);
        }
        if (!BuildConfig.DEBUG && !checkedOnLaunch) {
            checkedOnLaunch = true;
            check(false);
        }
    }

    void pause() { resumed = false; }

    void check(boolean manual) {
        if (busy || !resumed) return;
        busy = true;
        if (manual) show(new AlertDialog.Builder(activity, R.style.UpdateDialog).setTitle("Updates")
            .setMessage("Checking GitHub for Android releases…").setNegativeButton("Close", null));
        WORKER.execute(() -> {
            Release available = null;
            boolean failed = false;
            try {
                removeInstalledDownloads();
                available = findRelease(new JSONArray(preferences.getString("releases", "[]")), BuildConfig.VERSION_NAME);
                long elapsed = System.currentTimeMillis() - preferences.getLong("last_check", 0);
                if (manual || elapsed < 0 || elapsed >= CHECK_INTERVAL) {
                    String releases = readReleases();
                    available = findRelease(new JSONArray(releases), BuildConfig.VERSION_NAME);
                    preferences.edit().putString("releases", cachedRelease(available))
                        .putLong("last_check", System.currentTimeMillis()).apply();
                }
            } catch (IOException | JSONException e) {
                failed = true;
            }
            Release result = available;
            boolean error = failed;
            activity.runOnUiThread(() -> {
                busy = false;
                if (!resumed || (manual && (dialog == null || !dialog.isShowing()))) return;
                if (result != null) offer(result, null);
                else if (manual) show(new AlertDialog.Builder(activity, R.style.UpdateDialog).setTitle("Updates")
                    .setMessage(error ? "Couldn't check for updates. Check your connection and try again."
                        : "RTC Sleeper " + BuildConfig.VERSION_NAME + " is up to date.")
                    .setPositiveButton("OK", null));
            });
        });
    }

    private void show(AlertDialog.Builder builder) {
        if (dialog != null) dialog.dismiss();
        dialog = builder.show();
    }

    private void offer(Release release, String error) {
        File apk = file(release, ".apk");
        boolean ready = apk.isFile();
        String notes = release.notes().trim().isEmpty() ? "No release notes were provided." : release.notes().trim();
        String message = "Installed version " + BuildConfig.VERSION_NAME + "\n\n" + notes;
        if (error != null) message = error + "\n\n" + message;
        if (BuildConfig.DEBUG) {
            show(new AlertDialog.Builder(activity, R.style.UpdateDialog).setTitle("RTC Sleeper " + release.version())
                .setMessage(message + "\n\nInstall the signed RTC Sleeper release to receive in-app updates.")
                .setPositiveButton("OK", null));
            return;
        }
        String action = ready ? "Install" : file(release, ".part").isFile() ? "Resume Download" : "Download Now";
        show(new AlertDialog.Builder(activity, R.style.UpdateDialog).setTitle("RTC Sleeper " + release.version())
            .setMessage(message).setNegativeButton("Remind Me Later", null)
            .setPositiveButton(action, (d, w) -> transfer(release, ready)));
    }

    private void transfer(Release release, boolean install) {
        if (busy) return;
        busy = true;
        AtomicBoolean cancelled = new AtomicBoolean();
        ProgressDialog progress = new ProgressDialog(activity, R.style.UpdateDialog);
        progress.setTitle(install ? "Verifying update" : "Downloading update");
        progress.setProgressStyle(ProgressDialog.STYLE_HORIZONTAL);
        progress.setMax(100);
        progress.setIndeterminate(install);
        progress.setCancelable(false);
        if (!install) progress.setButton(AlertDialog.BUTTON_NEGATIVE, "Cancel",
            (d, w) -> cancelled.set(true));
        if (dialog != null) dialog.dismiss();
        dialog = progress;
        progress.show();
        WORKER.execute(() -> {
            String error = null;
            try {
                if (install) verify(release, file(release, ".apk"));
                else download(release, cancelled, progress);
            } catch (Exception e) {
                error = e.getMessage();
                if (error == null) error = "Couldn't complete the update. Try again.";
            }
            String result = error;
            activity.runOnUiThread(() -> {
                busy = false;
                progress.dismiss();
                if (!resumed || cancelled.get()) return;
                if (result == null && install) launchInstaller(file(release, ".apk"));
                else offer(release, result);
            });
        });
    }

    private void launchInstaller(File apk) {
        try {
            if (!activity.getPackageManager().canRequestPackageInstalls()) {
                pendingInstaller = apk;
                activity.startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                    Uri.parse("package:" + activity.getPackageName())));
                return;
            }
            Uri uri = FileProvider.getUriForFile(activity, activity.getPackageName() + ".updates", apk);
            Intent installer = new Intent(Intent.ACTION_VIEW);
            installer.setDataAndType(uri, "application/vnd.android.package-archive");
            installer.setClipData(ClipData.newRawUri("RTC Sleeper update", uri));
            installer.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            activity.startActivity(installer);
        } catch (RuntimeException e) {
            pendingInstaller = null;
            show(new AlertDialog.Builder(activity, R.style.UpdateDialog).setTitle("Updates")
                .setMessage("Couldn't open the Android package installer.").setPositiveButton("OK", null));
        }
    }

    private void download(Release release, AtomicBoolean cancelled, ProgressDialog progress) throws Exception {
        if (!directory.isDirectory() && !directory.mkdirs()) throw new IOException("Couldn't open update storage.");
        File partial = file(release, ".part");
        long offset = partial.length();
        if (offset > release.size()) {
            partial.delete();
            offset = 0;
        }
        if (offset < release.size()) {
            HttpURLConnection connection = open(release.url());
            try {
                connection.setRequestProperty("Accept-Encoding", "identity");
                if (offset > 0) connection.setRequestProperty("Range", "bytes=" + offset + "-");
                int status = connection.getResponseCode();
                if (status == HttpURLConnection.HTTP_OK) {
                    offset = 0;
                } else if (status != HttpURLConnection.HTTP_PARTIAL
                    || !validRange(connection.getHeaderField("Content-Range"), offset, release.size())) {
                    if (status == 416) partial.delete();
                    throw new IOException("GitHub couldn't resume the download. Try again.");
                }
                try (InputStream input = connection.getInputStream();
                     FileOutputStream output = new FileOutputStream(partial, offset > 0)) {
                    byte[] bytes = new byte[64 * 1024];
                    int lastPercent = -1;
                    int count;
                    while (!cancelled.get() && (count = input.read(bytes)) != -1) {
                        if (offset + count > release.size()) throw new IOException("The APK exceeded its release size.");
                        output.write(bytes, 0, count);
                        offset += count;
                        int percent = (int) (offset * 100 / release.size());
                        if (percent != lastPercent) {
                            activity.runOnUiThread(() -> progress.setProgress(percent));
                            lastPercent = percent;
                        }
                    }
                }
            } finally {
                connection.disconnect();
            }
        }
        if (cancelled.get()) return;
        if (partial.length() != release.size()) throw new IOException("Download interrupted. Resume to continue.");
        // Android's archive parser expects an APK filename.
        File apk = file(release, ".apk");
        if (!partial.renameTo(apk)) throw new IOException("Couldn't save the downloaded update.");
        verify(release, apk);
    }

    static boolean validRange(String header, long offset, long size) {
        return ("bytes " + offset + "-" + (size - 1) + "/" + size).equals(header);
    }

    private File file(Release release, String suffix) {
        return new File(directory, release.version() + "-" + release.digest() + suffix);
    }

    private void verify(Release release, File apk) throws Exception {
        try {
            MessageDigest sha256 = MessageDigest.getInstance("SHA-256");
            try (InputStream input = new FileInputStream(apk)) {
                byte[] buffer = new byte[64 * 1024];
                for (int count; (count = input.read(buffer)) != -1;) sha256.update(buffer, 0, count);
            }
            StringBuilder actual = new StringBuilder();
            for (byte b : sha256.digest()) actual.append(Character.forDigit(b >>> 4 & 15, 16)).append(Character.forDigit(b & 15, 16));
            if (apk.length() != release.size() || !release.digest().contentEquals(actual)) {
                throw new IOException("The APK failed its GitHub checksum. Download it again.");
            }

            PackageManager manager = activity.getPackageManager();
            int flags = Build.VERSION.SDK_INT >= 28 ? PackageManager.GET_SIGNING_CERTIFICATES : PackageManager.GET_SIGNATURES;
            PackageInfo installed = manager.getPackageInfo(activity.getPackageName(), flags);
            PackageInfo update = manager.getPackageArchiveInfo(apk.getAbsolutePath(), flags);
            if (update == null || !activity.getPackageName().equals(update.packageName)
                || !release.version().equals(update.versionName) || versionCode(update) <= versionCode(installed)
                || signatures(update).isEmpty() || !signatures(update).equals(signatures(installed))) {
                throw new IOException("The APK version, package name, or signing certificate doesn't match this app.");
            }
        } catch (Exception error) {
            apk.delete();
            throw error;
        }
    }

    private static long versionCode(PackageInfo info) {
        return Build.VERSION.SDK_INT >= 28 ? info.getLongVersionCode() : info.versionCode;
    }

    private static HashSet<Signature> signatures(PackageInfo info) {
        Signature[] signers = Build.VERSION.SDK_INT >= 28 && info.signingInfo != null
            ? info.signingInfo.getApkContentsSigners() : info.signatures;
        return signers == null ? new HashSet<>() : new HashSet<>(Arrays.asList(signers));
    }

    private void removeInstalledDownloads() {
        File[] files = directory.listFiles();
        if (files == null) return;
        for (File file : files) {
            String name = file.getName();
            int dash = name.indexOf('-');
            if (dash > 0 && VERSION.matcher(name.substring(0, dash)).matches()
                && compareVersions(name.substring(0, dash), BuildConfig.VERSION_NAME) <= 0) file.delete();
        }
    }

    private static HttpURLConnection open(String url) throws IOException {
        HttpURLConnection connection = (HttpURLConnection) new URL(url).openConnection();
        connection.setConnectTimeout(12_000);
        connection.setReadTimeout(15_000);
        connection.setRequestProperty("User-Agent", "RTC-Sleeper-Android/" + BuildConfig.VERSION_NAME);
        return connection;
    }

    private static String readReleases() throws IOException {
        HttpURLConnection connection = open(RELEASES);
        connection.setRequestProperty("Accept", "application/vnd.github+json");
        try (InputStream input = connection.getInputStream(); ByteArrayOutputStream output = new ByteArrayOutputStream()) {
            byte[] bytes = new byte[8192];
            for (int count; (count = input.read(bytes)) != -1;) {
                if (output.size() + count > MAX_RELEASE_BYTES) throw new IOException("GitHub release list is too large.");
                output.write(bytes, 0, count);
            }
            return new String(output.toByteArray(), StandardCharsets.UTF_8);
        } finally {
            connection.disconnect();
        }
    }

    private static String cachedRelease(Release release) throws JSONException {
        JSONArray cache = new JSONArray();
        if (release != null) cache.put(new JSONObject().put("tag_name", release.tag()).put("body", release.notes())
            .put("assets", new JSONArray().put(new JSONObject().put("name", APK_NAME)
                .put("browser_download_url", release.url()).put("digest", "sha256:" + release.digest()).put("size", release.size()))));
        return cache.toString();
    }

    static Release findRelease(JSONArray releases, String installed) {
        Release newest = null;
        for (int i = 0; i < releases.length(); i++) {
            JSONObject release = releases.optJSONObject(i);
            if (release == null || release.optBoolean("draft") || release.optBoolean("prerelease")) continue;
            String tag = release.optString("tag_name");
            if (!tag.startsWith(TAG_PREFIX)) continue;
            String version = tag.substring(TAG_PREFIX.length());
            if (!VERSION.matcher(version).matches() || compareVersions(version, installed) <= 0
                || (newest != null && compareVersions(version, newest.version()) <= 0)) continue;
            JSONArray assets = release.optJSONArray("assets");
            if (assets == null) continue;
            for (int j = 0; j < assets.length(); j++) {
                JSONObject asset = assets.optJSONObject(j);
                if (asset == null || !APK_NAME.equals(asset.optString("name"))) continue;
                String url = "https://github.com/" + REPO + "/releases/download/" + tag + "/" + APK_NAME;
                String digest = asset.optString("digest");
                long size = asset.optLong("size");
                if (url.equals(asset.optString("browser_download_url")) && digest.matches("sha256:[a-f0-9]{64}")
                    && size > 0 && size <= MAX_APK_BYTES) {
                    newest = new Release(tag, release.isNull("body") ? "" : release.optString("body"),
                        url, digest.substring(7), size);
                    break;
                }
            }
        }
        return newest;
    }

    private static int compareVersions(String first, String second) {
        Matcher a = VERSION.matcher(first);
        Matcher b = VERSION.matcher(second);
        if (!a.matches() || !b.matches()) return 0;
        for (int i = 1; i <= 3; i++) {
            String x = a.group(i), y = b.group(i);
            int cmp = Integer.compare(x.length(), y.length());
            if (cmp == 0) cmp = x.compareTo(y);
            if (cmp != 0) return cmp;
        }
        return 0;
    }
}
