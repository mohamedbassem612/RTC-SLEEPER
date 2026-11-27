package com.mohamedbassem.rtcsleeper;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import androidx.test.ext.junit.runners.AndroidJUnit4;
import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;

@RunWith(AndroidJUnit4.class)
public final class AppUpdatesTest {
    private JSONObject release(String tag) throws Exception {
        JSONObject asset = new JSONObject().put("name", "app-release.apk")
            .put("browser_download_url", "https://github.com/mohamedbassem612/RTC-SLEEPER/releases/download/"
                + tag + "/app-release.apk")
            .put("digest", "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
            .put("size", 1024);
        return new JSONObject().put("tag_name", tag).put("body", "Release notes")
            .put("assets", new JSONArray().put(asset));
    }

    @Test public void selectsOnlyNewerStableAndroidApks() throws Exception {
        JSONObject wrongHost = release("android-v0.200.0");
        wrongHost.getJSONArray("assets").getJSONObject(0)
            .put("browser_download_url", "https://example.org/app-release.apk");
        JSONObject incomplete = release("android-v0.100.0");
        incomplete.getJSONArray("assets").getJSONObject(0).remove("digest");
        JSONArray releases = new JSONArray().put(release("v2.0.1")).put(release("android-v0.9.5"))
            .put(release("android-v0.10.0")).put(release("android-v0.90.0").put("draft", true))
            .put(release("android-v0.99.0").put("prerelease", true)).put(incomplete).put(wrongHost);
        AppUpdates.Release selected = AppUpdates.findRelease(releases, "0.9.1");
        assertEquals("0.10.0", selected.version());
        assertEquals("Release notes", selected.notes());
        assertNull(AppUpdates.findRelease(releases, "0.10.0"));
    }

    @Test public void checksResumeOffsetAndExpectedTotal() {
        assertTrue(AppUpdates.validRange("bytes 512-1023/1024", 512, 1024));
        assertFalse(AppUpdates.validRange("bytes 0-1023/1024", 512, 1024));
        assertFalse(AppUpdates.validRange("bytes 512-1023/2048", 512, 1024));
        assertFalse(AppUpdates.validRange(null, 512, 1024));
    }
}
