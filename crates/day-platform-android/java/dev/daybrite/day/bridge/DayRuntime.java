// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
package dev.daybrite.day.bridge;

import android.graphics.Bitmap;
import android.util.Size;
import java.io.ByteArrayOutputStream;

/** Shared Android context and UI-thread dispatch, independent of the widget backend. */
public class DayRuntime {
    /** Current host context; the host updates it before initialization and on recreation. */
    public static volatile android.content.Context ctx;
    public static final android.os.Handler main =
            new android.os.Handler(android.os.Looper.getMainLooper());
    protected DayRuntime() {}
    /** Attach process services when Android starts a Worker or Service without an Activity. */
    public static synchronized void startServices(android.content.Context context) {
        if (ctx == null) ctx = context.getApplicationContext();
        String library = "dayapp";
        try {
            android.content.pm.ApplicationInfo info = context.getPackageManager()
                    .getApplicationInfo(context.getPackageName(), android.content.pm.PackageManager.GET_META_DATA);
            if (info.metaData != null) library = info.metaData.getString("day.lib", library);
        } catch (android.content.pm.PackageManager.NameNotFoundException e) {
            throw new IllegalStateException(e);
        }
        System.loadLibrary(library);
        initializeServices();
    }
    private static native void initializeServices();
    /** The app cache dir (app-writable temp area for save staging). */
    public static String cacheDirPath() {
        try {
            return ctx.getCacheDir().getAbsolutePath();
        } catch (Exception e) {
            android.util.Log.w("Day", "cacheDirPath failed", e);
            return "";
        }
    }

    /** The app-private files dir (app-writable, persistent; for app data stores). */
    public static String filesDirPath() {
        try {
            return ctx.getFilesDir().getAbsolutePath();
        } catch (Exception e) {
            android.util.Log.w("Day", "filesDirPath failed", e);
            return "";
        }
    }

    public static byte[] downsample(byte[] input, int side) {
        if (android.os.Build.VERSION.SDK_INT < 28) return new byte[0];
        try {
            Bitmap b = android.graphics.ImageDecoder.decodeBitmap(
                android.graphics.ImageDecoder.createSource(java.nio.ByteBuffer.wrap(input)),
                (decoder, info, source) -> {
                    Size size = info.getSize();
                    int w = size.getWidth(), h = size.getHeight();
                    double scale = Math.min(1.0, (double)side / Math.max(w, h));
                    decoder.setTargetSize(Math.max(1, (int)(w * scale)), Math.max(1, (int)(h * scale)));
                    decoder.setAllocator(android.graphics.ImageDecoder.ALLOCATOR_SOFTWARE);
                });
            try {
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                b.compress(b.hasAlpha() ? Bitmap.CompressFormat.PNG : Bitmap.CompressFormat.JPEG, 86, bytes);
                return bytes.toByteArray();
            } finally {
                b.recycle();
            }
        } catch (Exception e) {
            return new byte[0];
        }
    }
}
