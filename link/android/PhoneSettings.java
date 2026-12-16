package icu.demacia1314.codex;

import android.accessibilityservice.AccessibilityServiceInfo;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.os.Bundle;
import android.provider.Settings;
import android.view.accessibility.AccessibilityManager;

/** Navigate to system Settings. Only the system UI can grant accessibility. */
final class PhoneSettings {
    private PhoneSettings() {}

    static String status(Context context) {
        if(PhoneUse.bound())return "bound";
        if(enabled(context))return "enabled";
        ComponentName ours=new ComponentName(context,PhoneUse.class);
        try {
            AccessibilityManager manager=context.getSystemService(AccessibilityManager.class);
            for(AccessibilityServiceInfo info:manager.getInstalledAccessibilityServiceList()){
                android.content.pm.ServiceInfo s=info.getResolveInfo().serviceInfo;
                if(ours.equals(new ComponentName(s.packageName,s.name)))return "off";
            }
        }catch(RuntimeException unavailable){return "unknown";}
        return "missing";
    }

    static boolean enabled(Context context) {
        ComponentName ours=new ComponentName(context, PhoneUse.class);
        AccessibilityManager manager=context.getSystemService(AccessibilityManager.class);
        if (manager==null) return false;
        try {
            for (AccessibilityServiceInfo info:manager.getEnabledAccessibilityServiceList(
                    AccessibilityServiceInfo.FEEDBACK_ALL_MASK)) {
                if (info.getId()!=null && ours.equals(ComponentName.unflattenFromString(info.getId()))) return true;
            }
        } catch (RuntimeException unavailable) { /* Rely on the actual binding. */ }
        return false;
    }

    static void open(CoreHost host) {
        ComponentName service=new ComponentName(host,PhoneUse.class);
        String key=service.flattenToString();
        // Not exported to regular apps on stock Android. Use the direct
        // destination only when the system actually makes it available.
        Intent details=new Intent("android.settings.ACCESSIBILITY_DETAILS_SETTINGS")
            .putExtra(Intent.EXTRA_COMPONENT_NAME,key);
        try {
            ResolveInfo match=host.getPackageManager().resolveActivity(details,PackageManager.MATCH_DEFAULT_ONLY);
            if (match!=null && match.activityInfo!=null && match.activityInfo.exported &&
                    (match.activityInfo.applicationInfo.flags & ApplicationInfo.FLAG_SYSTEM)!=0 &&
                    (match.activityInfo.permission==null ||
                        host.checkSelfPermission(match.activityInfo.permission)==PackageManager.PERMISSION_GRANTED)) {
                host.startActivity(details.setPackage(match.activityInfo.packageName));
                return;
            }
        } catch (RuntimeException unsupported) { /* OEM may restrict even a resolved target. */ }

        // AOSP Settings accepts a preference key for highlighting. OEMs that
        // ignore it still open their normal accessibility page.
        Bundle args=new Bundle();
        args.putString(":settings:fragment_args_key",key);
        host.startActivity(new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)
            .putExtra(":settings:fragment_args_key",key)
            .putExtra(":settings:show_fragment_args",args));
        host.toast(host.tr("打开「Codex Phone Use」","Turn on Codex Phone Use"));
    }
}
