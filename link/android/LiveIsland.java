package icu.demacia1314.codex;

import android.app.*;
import android.content.*;
import android.content.pm.PackageManager;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.os.*;
import android.provider.Settings;
import java.lang.ref.WeakReference;
import java.lang.reflect.*;
import java.nio.charset.StandardCharsets;
import java.util.Locale;
import java.util.UUID;
import org.json.*;

/**
 * Real system Dynamic Island / Live Activity integration.
 *
 * Uses native OS Live Updates APIs instead of a fake overlay pill:
 * - Android 16+ (API 36) Promoted Ongoing Live Updates (ColorOS 16 Fluid Cloud,
 *   OriginOS 6 Atomic Island, HyperOS 3 Super Island, One UI 8 Now Bar, Pixel).
 * - Xiaomi HyperOS 2/3 Focus Notification / Super Island (miui.focus.param).
 * - Meizu Flyme Live Notification (is_live).
 * - Standard high-visibility chronometer live status notification on Android 8-15.
 */
public final class LiveIsland {
    static final int PERMISSION_REQUEST = 487;
    private static final int NOTICE = 4702;
    private static final String CHANNEL = "codex.live.island";
    private static final String PIC_APP = "miui.focus.pic_app";
    private static final int MAX_MIUI_PARAM_BYTES = 3072;

    enum Tone { ACTIVE, WAIT, DONE, ERROR }

    private static Handler mainHandler;
    private static Handler main() {
        Handler h = mainHandler;
        if (h == null) {
            Looper looper = Looper.getMainLooper();
            if (looper != null) {
                h = new Handler(looper);
                mainHandler = h;
            }
        }
        return h;
    }
    private static WeakReference<CoreHost> hostRef = new WeakReference<>(null);
    private static Uri stopToken;
    private static boolean live;
    private static long startedAt;
    private static int steps;
    private static String appLabel = "";
    private static String shortLabel = "";
    private static String detailLabel = "";
    private static Tone tone = Tone.ACTIVE;
    private static Runnable pendingDismiss;
    private static Boolean hyperOsFocus;

    private LiveIsland() {}

    public static final class Stop extends BroadcastReceiver {
        @Override public void onReceive(Context context, Intent intent) {
            Uri expected = stopToken;
            if (expected == null || intent == null || !expected.equals(intent.getData())) return;
            CoreHost host = hostRef.get();
            if (host != null && !host.isFinishing() && !host.isDestroyed()) {
                Handler h = main();
                if (h != null) h.post(host::stopTask);
                else host.stopTask();
            }
        }
    }

    static boolean hasNotifyPermission(Context context) {
        if (Build.VERSION.SDK_INT < 33) return true;
        try {
            return context.checkSelfPermission("android.permission.POST_NOTIFICATIONS")
                == PackageManager.PERMISSION_GRANTED;
        } catch (RuntimeException ignored) {
            return false;
        }
    }

    static void requestPermissionIfNeeded(CoreHost host) {
        if (host == null || Build.VERSION.SDK_INT < 33) return;
        if (hasNotifyPermission(host)) return;
        try {
            host.requestPermissions(new String[]{"android.permission.POST_NOTIFICATIONS"}, PERMISSION_REQUEST);
        } catch (RuntimeException ignored) {}
    }

    static boolean ready(Context context) {
        if (context == null || !hasNotifyPermission(context)) return false;
        try {
            NotificationManager nm = context.getSystemService(NotificationManager.class);
            if (nm == null || !nm.areNotificationsEnabled()) return false;
            NotificationChannel ch = nm.getNotificationChannel(CHANNEL);
            return ch == null || ch.getImportance() >= NotificationManager.IMPORTANCE_DEFAULT;
        } catch (RuntimeException ignored) {
            return false;
        }
    }

    static boolean promoted(Context context) {
        if (!ready(context)) return false;
        if (Build.VERSION.SDK_INT >= 36) {
            try {
                NotificationManager nm = context.getSystemService(NotificationManager.class);
                Method m = NotificationManager.class.getMethod("canPostPromotedNotifications");
                Object result = m.invoke(nm);
                if (result instanceof Boolean) return (Boolean) result;
            } catch (Throwable ignored) {}
        }
        if (isXiaomiFamily()) return canShowHyperOsFocus(context);
        return true;
    }

    static void openSettings(CoreHost host) {
        if (host == null) return;
        ensureChannel(host, host.zh);
        if (Build.VERSION.SDK_INT >= 36) {
            try {
                Intent promoted = new Intent("android.settings.MANAGE_APP_PROMOTED_NOTIFICATIONS")
                    .setData(Uri.parse("package:" + host.getPackageName()));
                if (promoted.resolveActivity(host.getPackageManager()) != null) {
                    host.startActivity(promoted);
                    return;
                }
            } catch (RuntimeException ignored) {}
        }
        try {
            NotificationManager nm = host.getSystemService(NotificationManager.class);
            if (nm != null && nm.areNotificationsEnabled()) {
                host.startActivity(new Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
                    .putExtra(Settings.EXTRA_APP_PACKAGE, host.getPackageName())
                    .putExtra(Settings.EXTRA_CHANNEL_ID, CHANNEL));
                return;
            }
        } catch (RuntimeException ignored) {}
        try {
            host.startActivity(new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                .putExtra(Settings.EXTRA_APP_PACKAGE, host.getPackageName()));
        } catch (RuntimeException unavailable) {
            host.toast(host.tr("请在系统设置中开启通知与实况窗权限", "Enable notifications and Live Updates in system settings"));
        }
    }

    static void start(CoreHost host) {
        if (host == null) return;
        hostRef = new WeakReference<>(host);
        cancelPendingDismiss();
        live = true;
        startedAt = System.currentTimeMillis();
        steps = 0;
        appLabel = "";
        shortLabel = host.tr("思考中", "Think");
        detailLabel = host.tr("正在思考…", "Thinking…");
        tone = Tone.ACTIVE;
        stopToken = Uri.fromParts("codex-island", UUID.randomUUID().toString(), null);
        if (host.phoneIslandEnabled()) post(host, true);
    }

    static void phase(CoreHost host, String chip, String detail) {
        if (host == null || !live) return;
        hostRef = new WeakReference<>(host);
        if (!appLabel.isEmpty()) return; // Do not clobber active Phone Use step info.
        shortLabel = chip == null ? "" : chip;
        detailLabel = detail == null ? "" : detail;
        tone = Tone.ACTIVE;
        if (host.phoneIslandEnabled()) post(host, true);
    }

    static void step(CoreHost host, String app, String chip, String detail, Tone nextTone, boolean countStep) {
        if (host == null) return;
        hostRef = new WeakReference<>(host);
        cancelPendingDismiss();
        if (!live) {
            live = true;
            startedAt = System.currentTimeMillis();
            steps = 0;
            stopToken = Uri.fromParts("codex-island", UUID.randomUUID().toString(), null);
        }
        if (countStep) steps++;
        if (app != null && !app.isEmpty()) appLabel = app;
        if (chip != null && !chip.isEmpty()) shortLabel = chip;
        if (detail != null && !detail.isEmpty()) detailLabel = detail;
        tone = nextTone == null ? Tone.ACTIVE : nextTone;
        if (host.phoneIslandEnabled()) post(host, true);
    }

    static void finish(CoreHost host, boolean ok, String note) {
        if (host == null) return;
        boolean wasLive = live;
        live = false;
        stopToken = null;
        if (!wasLive || !host.phoneIslandEnabled()) {
            clear(host);
            return;
        }
        // When user is already viewing Codex in foreground, dismiss immediately;
        // when in another app (e.g. Phone Use), briefly show done/stopped status.
        if (host.canAdvance()) {
            clear(host);
            return;
        }
        tone = ok ? Tone.DONE : Tone.ERROR;
        shortLabel = ok ? host.tr("已完成", "Done") : host.tr("已停止", "Stopped");
        detailLabel = (note != null && !note.isEmpty()) ? note : shortLabel;
        post(host, false);
        scheduleDismiss(host.getApplicationContext(), 2800L);
    }

    static void preview(CoreHost host) {
        if (host == null || !host.phoneIslandEnabled() || live) return;
        if (!ready(host)) return;
        hostRef = new WeakReference<>(host);
        cancelPendingDismiss();
        startedAt = System.currentTimeMillis();
        steps = 0;
        appLabel = "";
        shortLabel = host.tr("已就绪", "Ready");
        detailLabel = host.tr("系统实况灵动岛已开启", "System Live Island is active");
        tone = Tone.DONE;
        post(host, true);
        scheduleDismiss(host.getApplicationContext(), 2800L);
    }

    static void clear(Context context) {
        cancelPendingDismiss();
        live = false;
        stopToken = null;
        steps = 0;
        appLabel = "";
        shortLabel = "";
        detailLabel = "";
        if (context == null) return;
        try {
            NotificationManager nm = context.getSystemService(NotificationManager.class);
            if (nm != null) nm.cancel(NOTICE);
        } catch (RuntimeException ignored) {}
    }

    private static void cancelPendingDismiss() {
        if (pendingDismiss != null) {
            Handler h = main();
            if (h != null) h.removeCallbacks(pendingDismiss);
            pendingDismiss = null;
        }
    }

    private static void scheduleDismiss(Context appCtx, long delayMs) {
        cancelPendingDismiss();
        Runnable task = () -> {
            pendingDismiss = null;
            if (!live) {
                try {
                    NotificationManager nm = appCtx.getSystemService(NotificationManager.class);
                    if (nm != null) nm.cancel(NOTICE);
                } catch (RuntimeException ignored) {}
            }
        };
        pendingDismiss = task;
        Handler h = main();
        if (h != null) h.postDelayed(task, delayMs);
    }

    private static void ensureChannel(Context context, boolean zh) {
        try {
            NotificationManager nm = context.getSystemService(NotificationManager.class);
            if (nm == null) return;
            // Android 16 Live Updates requires IMPORTANCE_DEFAULT or higher;
            // disable sound/vibration so silent updates never chime.
            NotificationChannel ch = new NotificationChannel(
                CHANNEL,
                zh ? "灵动岛 · 实况通知" : "Live Island · Live Updates",
                NotificationManager.IMPORTANCE_DEFAULT);
            ch.setDescription(zh ? "任务运行与手机操作的系统实况灵动岛" : "System Live Island for active tasks and Phone Use");
            ch.setSound(null, null);
            ch.enableVibration(false);
            ch.setShowBadge(false);
            ch.setLockscreenVisibility(Notification.VISIBILITY_PUBLIC);
            nm.createNotificationChannel(ch);
        } catch (RuntimeException ignored) {}
    }

    private static void post(CoreHost host, boolean ongoing) {
        if (!ready(host)) return;
        try {
            boolean zh = host.zh;
            ensureChannel(host, zh);
            int iconRes = host.getResources().getIdentifier("transfer", "drawable", host.getPackageName());
            if (iconRes == 0) iconRes = android.R.drawable.stat_notify_sync;

            String title = appLabel.isEmpty() ? "Codex" : "Codex · " + appLabel;
            String stepSuffix = steps > 0 ? (zh ? " · 第 " + steps + " 步" : " · Step " + steps) : "";
            String baseDetail = detailLabel.isEmpty() ? (zh ? "正在运行…" : "Working…") : detailLabel;
            String content = baseDetail + stepSuffix;
            String chip = clampChip(shortLabel.isEmpty() ? (zh ? "运行中" : "Live") : shortLabel);

            int flags = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;
            Intent openIntent = new Intent(host, LinkActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT);
            PendingIntent openPi = PendingIntent.getActivity(host, 4702, openIntent, flags);

            Notification.Builder b = new Notification.Builder(host, CHANNEL)
                .setSmallIcon(iconRes)
                .setColor(accentColor(tone))
                .setColorized(false) // Mandatory: colorized notifications are disqualified from Live Updates.
                .setCategory(Notification.CATEGORY_PROGRESS)
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .setContentTitle(title)
                .setContentText(content)
                .setContentIntent(openPi)
                .setOnlyAlertOnce(true)
                .setOngoing(ongoing)
                .setAutoCancel(!ongoing)
                .setShowWhen(true)
                .setWhen(startedAt > 0 ? startedAt : System.currentTimeMillis())
                .setUsesChronometer(ongoing);

            if (ongoing) {
                b.addAction(new Notification.Action.Builder(
                    null, zh ? "返回 Codex" : "Open Codex", openPi).build());
                if (stopToken != null) {
                    Intent stopIntent = new Intent(host, Stop.class).setData(stopToken);
                    PendingIntent stopPi = PendingIntent.getBroadcast(
                        host, 4703, stopIntent, flags | PendingIntent.FLAG_ONE_SHOT);
                    b.addAction(new Notification.Action.Builder(
                        null, zh ? "停止" : "Stop", stopPi).build());
                }
            }

            Bundle extras = new Bundle();
            if (ongoing) {
                extras.putBoolean("android.requestPromotedOngoing", true);
                applyAndroid16LiveUpdate(b, chip, steps, accentColor(tone));
            }

            if (isXiaomiFamily() && canShowHyperOsFocus(host)) {
                String param = buildHyperOsParam(title, content, appLabel, chip, steps, zh);
                if (param != null) {
                    extras.putString("miui.focus.param", param);
                    Bundle pics = new Bundle();
                    pics.putParcelable(PIC_APP, Icon.createWithResource(host, iconRes));
                    extras.putBundle("miui.focus.pics", pics);
                }
            } else if (isFlyme()) {
                extras.putBoolean("is_live", true);
                extras.putInt("live_capsule_bg_color", 0xff0d1218);
                extras.putInt("live_capsule_content_color", accentColor(tone));
            }

            b.addExtras(extras);
            NotificationManager nm = host.getSystemService(NotificationManager.class);
            if (nm != null) nm.notify(NOTICE, b.build());
        } catch (RuntimeException ignored) {}
    }

    private static void applyAndroid16LiveUpdate(Notification.Builder b, String chip, int step, int color) {
        if (Build.VERSION.SDK_INT < 36) return;
        try {
            Method req = Notification.Builder.class.getMethod("setRequestPromotedOngoing", boolean.class);
            req.invoke(b, true);
        } catch (Throwable ignored) {}
        try {
            Method shortText = Notification.Builder.class.getMethod("setShortCriticalText", String.class);
            shortText.invoke(b, chip);
        } catch (Throwable ignored) {}
        try {
            Class<?> styleClass = Class.forName("android.app.Notification$ProgressStyle");
            Object style = styleClass.getDeclaredConstructor().newInstance();
            if (step > 0) {
                int progress = Math.min(95, 12 + step * 11);
                try {
                    Class<?> segClass = Class.forName("android.app.Notification$ProgressStyle$Segment");
                    Object seg = segClass.getDeclaredConstructor(int.class).newInstance(100);
                    segClass.getMethod("setColor", int.class).invoke(seg, color);
                    styleClass.getMethod("addProgressSegment", segClass).invoke(style, seg);
                } catch (Throwable ignored) {}
                styleClass.getMethod("setProgress", int.class).invoke(style, progress);
            } else {
                styleClass.getMethod("setProgressIndeterminate", boolean.class).invoke(style, true);
            }
            b.setStyle((Notification.Style) style);
        } catch (Throwable ignored) {}
    }

    static String clampChip(String text) {
        if (text == null) return "Live";
        String clean = text.trim();
        if (clean.isEmpty()) return "Live";
        if (clean.codePointCount(0, clean.length()) <= 7) return clean;
        return clean.substring(0, clean.offsetByCodePoints(0, 7));
    }

    /**
     * Build Xiaomi HyperOS Super Island / Focus Notification JSON payload.
     * Kept strictly under 3072 UTF-8 bytes as required by HyperOS SystemUI.
     */
    static String buildHyperOsParam(String title, String content, String app, String chip, int step, boolean zh) {
        try {
            String leftSub = (app == null || app.isEmpty()) ? (zh ? "运行中" : "Active") : app;
            String rightSub = step > 0 ? (zh ? "第 " + step + " 步" : "Step " + step) : (zh ? "实时" : "Live");
            String ticker = "Codex · " + chip;

            JSONObject pic = new JSONObject().put("type", 1).put("pic", PIC_APP);
            JSONObject baseInfo = new JSONObject()
                .put("type", 1)
                .put("title", trimText(title, 36))
                .put("content", trimText(content, 72))
                .put("colorTitle", "#FFFFFF")
                .put("colorContent", "#B3FFFFFF");

            JSONObject leftArea = new JSONObject()
                .put("type", 1)
                .put("picInfo", new JSONObject().put("type", 1).put("pic", PIC_APP))
                .put("textInfo", new JSONObject()
                    .put("title", "Codex")
                    .put("content", trimText(leftSub, 14)));

            JSONObject rightText = new JSONObject()
                .put("title", trimText(chip, 10))
                .put("content", trimText(rightSub, 12));

            JSONObject island = new JSONObject()
                .put("islandProperty", 1)
                .put("bigIslandArea", new JSONObject()
                    .put("imageTextInfoLeft", leftArea)
                    .put("textInfo", rightText))
                .put("smallIslandArea", new JSONObject()
                    .put("picInfo", new JSONObject().put("type", 1).put("pic", PIC_APP)));

            JSONObject paramV2 = new JSONObject()
                .put("business", "codex_live")
                .put("ticker", trimText(ticker, 24))
                .put("tickerPic", PIC_APP)
                .put("enableFloat", false)
                .put("updatable", true)
                .put("aodTitle", trimText(ticker, 24))
                .put("baseInfo", baseInfo)
                .put("picInfo", pic)
                .put("param_island", island);

            String json = new JSONObject().put("param_v2", paramV2).toString();
            return json.getBytes(StandardCharsets.UTF_8).length < MAX_MIUI_PARAM_BYTES ? json : null;
        } catch (JSONException ignored) {
            return null;
        }
    }

    private static String trimText(String s, int maxCodePoints) {
        if (s == null) return "";
        String t = s.trim();
        if (t.codePointCount(0, t.length()) <= maxCodePoints) return t;
        return t.substring(0, t.offsetByCodePoints(0, maxCodePoints));
    }

    private static int accentColor(Tone t) {
        switch (t) {
            case WAIT: return 0xffffc857;
            case ERROR: return 0xffff6b84;
            case DONE:
            case ACTIVE:
            default: return 0xff23c693;
        }
    }

    private static boolean isXiaomiFamily() {
        String m = ((Build.MANUFACTURER == null ? "" : Build.MANUFACTURER) + " "
            + (Build.BRAND == null ? "" : Build.BRAND)).toLowerCase(Locale.ROOT);
        return m.contains("xiaomi") || m.contains("redmi") || m.contains("poco");
    }

    private static boolean isFlyme() {
        String m = ((Build.MANUFACTURER == null ? "" : Build.MANUFACTURER) + " "
            + (Build.BRAND == null ? "" : Build.BRAND)).toLowerCase(Locale.ROOT);
        return m.contains("meizu");
    }

    private static boolean canShowHyperOsFocus(Context context) {
        if (hyperOsFocus != null) return hyperOsFocus;
        boolean supported = false;
        try {
            Bundle result = context.getContentResolver().call(
                Uri.parse("content://miui.statusbar.notification.public"),
                "canShowFocus",
                context.getPackageName(),
                null);
            supported = result != null && result.getBoolean("canShowFocus", false);
        } catch (RuntimeException ignored) {}
        hyperOsFocus = supported;
        return supported;
    }
}
