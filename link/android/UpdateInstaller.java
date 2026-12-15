package icu.demacia1314.codex;

import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.os.Build;
import java.io.File;
import java.io.FileInputStream;
import java.io.OutputStream;
import java.util.Arrays;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

// Platform bridge only. Rust fetches and hashes one release into private cache.
// Android verifies the signing identity again and owns the interactive install.
public final class UpdateInstaller {
    static final AtomicReference<String> status = new AtomicReference<>("");
    private static final AtomicBoolean busy = new AtomicBoolean(false);
    private static final String ACTION = "icu.demacia1314.codex.INSTALL_RESULT";

    private static SharedPreferences state(Context c) {
        return c.getSharedPreferences("updates", Context.MODE_PRIVATE);
    }
    static boolean checkNow(Context c) {
        SharedPreferences p = state(c);
        int orphan = p.getInt("session", -1);
        if (orphan >= 0 && !busy.get()) {
            new Thread(() -> {
                abandon(c, orphan);
                if (p.getInt("session", -1) == orphan) p.edit().remove("session").apply();
            }, "installer-recovery").start();
        }
        long now = System.currentTimeMillis();
        long last = p.getLong("last", 0);
        if (last <= now && now - last < 12 * 3600_000L) return false;
        p.edit().putLong("last", now).apply();
        return true;
    }
    private static void abandon(Context c, int id) {
        if (id < 0) return;
        try { c.getPackageManager().getPackageInstaller().abandonSession(id); }
        catch (RuntimeException alreadyClosed) { /* Android may already have removed it. */ }
    }
    private static void finish(Context c, String value) {
        state(c).edit().remove("session").apply();
        busy.set(false);
        status.set(value);
        LinkActivity.signal(16);
    }
    static String start(LinkActivity activity, String version) {
        if (!activity.getPackageManager().canRequestPackageInstalls()) {
            activity.requestInstallAccess(version);
            return "pending";
        }
        if (!busy.compareAndSet(false, true)) return "pending";
        Context c = activity.getApplicationContext();
        new Thread(() -> stage(c, version), "installer").start();
        return "pending";
    }
    static void denied(Context c) {
        finish(c, "permission");
    }

    private static void stage(Context c, String version) {
        File file = new File(c.getCacheDir(), "link-update.apk");
        int id = -1;
        try {
            PackageManager pm = c.getPackageManager();
            String pkg = c.getPackageName();
            PackageInfo here = pm.getPackageInfo(pkg, PackageManager.GET_SIGNATURES);
            PackageInfo next = pm.getPackageArchiveInfo(file.getAbsolutePath(), PackageManager.GET_SIGNATURES);
            if (next == null || !pkg.equals(next.packageName) || !version.equals(next.versionName)
                    || next.versionCode <= here.versionCode || here.signatures == null
                    || here.signatures.length == 0 || !Arrays.equals(here.signatures, next.signatures))
            {
                finish(c, "package");
                return;
            }

            PackageInstaller service = pm.getPackageInstaller();
            PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(
                    PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName(pkg);
            params.setSize(file.length());
            if (Build.VERSION.SDK_INT >= 31)
                params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED);
            id = service.createSession(params);
            if (!state(c).edit().putInt("session", id).commit())
                throw new java.io.IOException("Cannot record session");
            try (PackageInstaller.Session session = service.openSession(id)) {
                try (FileInputStream source = new FileInputStream(file);
                     OutputStream sink = session.openWrite("base.apk", 0, file.length())) {
                    byte[] buffer = new byte[64 * 1024];
                    int n;
                    while ((n = source.read(buffer)) > 0) sink.write(buffer, 0, n);
                    session.fsync(sink);
                }
                // No private APK needs to survive the system confirmation dialog.
                file.delete();
                Intent done = new Intent(c, Result.class).setAction(ACTION);
                int flags = PendingIntent.FLAG_UPDATE_CURRENT;
                if (Build.VERSION.SDK_INT >= 31) flags |= PendingIntent.FLAG_MUTABLE;
                PendingIntent callback = PendingIntent.getBroadcast(c, id, done, flags);
                session.commit(callback.getIntentSender());
            }
        } catch (Exception e) {
            abandon(c, id);
            finish(c, e instanceof java.io.IOException ? "storage" :
                    e instanceof SecurityException ? "blocked" : "failed");
        } finally {
            file.delete();
        }
    }
    public static final class Result extends BroadcastReceiver {
        @Override public void onReceive(Context c, Intent i) {
            if (!ACTION.equals(i.getAction())) return;
            int id = i.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1);
            if (id < 0 || id != state(c).getInt("session", -1)) return;
            int result = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
            if (result == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                Intent confirm = i.getParcelableExtra(Intent.EXTRA_INTENT);
                try {
                    if (confirm != null) {
                        c.startActivity(confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                        return;
                    }
                } catch (RuntimeException ignored) { /* Fall through and release the session. */ }
            }
            if (result == PackageInstaller.STATUS_SUCCESS) {
                state(c).edit().remove("session").apply();
                busy.set(false);
                return;
            }
            abandon(c, id);
            switch (result) {
                case PackageInstaller.STATUS_FAILURE_ABORTED: finish(c,"cancelled"); break;
                case PackageInstaller.STATUS_FAILURE_STORAGE: finish(c,"storage"); break;
                case PackageInstaller.STATUS_FAILURE_BLOCKED: finish(c,"blocked"); break;
                case PackageInstaller.STATUS_FAILURE_INCOMPATIBLE: finish(c,"incompatible"); break;
                case PackageInstaller.STATUS_FAILURE_INVALID:
                case PackageInstaller.STATUS_FAILURE_CONFLICT: finish(c,"package"); break;
                default: finish(c,"failed");
            }
        }
    }
}
