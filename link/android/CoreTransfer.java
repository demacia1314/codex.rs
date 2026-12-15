package icu.demacia1314.codex;

import android.app.*;
import android.content.*;
import android.content.pm.ServiceInfo;
import android.net.Uri;
import android.os.Build;
import android.os.IBinder;
import android.provider.Settings;
import java.util.UUID;

// Keep an explicitly started Core network transfer alive across external
// pickers or Home. This service never opens a file, starts Core or replays
// a request. The activity still owns the transfer and the only cancel key.
public final class CoreTransfer extends Service {
    private static final int NOTICE=4701;
    private static final String CHANNEL="core.transfer";
    private static final class Ticket {
        final CoreProcess core;
        final Object request;
        final Uri id=Uri.fromParts("transfer",UUID.randomUUID().toString(),null);
        Ticket(CoreProcess c,Object r){core=c;request=r;}
    }
    // Activity, receiver and service callbacks all run on the main looper.
    private static Ticket current;
    private static CoreTransfer live;

    static void protect(CoreProcess core,Object request) {
        if(core==null || request==null || core.owner.isFinishing() || core.owner.isDestroyed())return;
        if(current!=null && current.core==core && current.request==request)return;
        current=new Ticket(core,request);
        try {
            core.owner.startForegroundService(new Intent(core.owner,CoreTransfer.class));
        } catch(RuntimeException denied) {
            // The OS can deny background execution. Leave the original
            // connection alone and let normal completion/error handling run.
            release(core);
        }
    }

    static void release(CoreProcess core) {
        if(current==null || current.core!=core)return;
        current=null;
        if(live!=null)live.finishTransfer();
    }
    private static void cancel(Ticket ticket) {
        if(ticket==null || current!=ticket)return;
        ticket.core.cancelTransfer(ticket.request);
        release(ticket.core);
    }
    public static final class Stop extends BroadcastReceiver {
        @Override public void onReceive(Context context,Intent intent) {
            Ticket ticket=current;
            if(ticket!=null && ticket.id.equals(intent.getData()))cancel(ticket);
        }
    }
    static boolean noticesEnabled(CoreHost host) {
        try {
            NotificationManager manager=host.getSystemService(NotificationManager.class);
            if(!manager.areNotificationsEnabled())return false;
            NotificationChannel channel=manager.getNotificationChannel(CHANNEL);
            return channel==null || channel.getImportance()!=NotificationManager.IMPORTANCE_NONE;
        } catch(RuntimeException unavailable) {return false;}
    }
    private static void channel(Context context,boolean zh) {
        NotificationChannel channel=new NotificationChannel(CHANNEL,zh?"本机任务":"On-device tasks",
            NotificationManager.IMPORTANCE_LOW);
        channel.setShowBadge(false);
        channel.setSound(null,null);
        context.getSystemService(NotificationManager.class).createNotificationChannel(channel);
    }
    static void settings(CoreHost host) {
        try {
            if(host.getSystemService(NotificationManager.class).areNotificationsEnabled()) {
                channel(host,host.zh);
                host.startActivity(new Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
                    .putExtra(Settings.EXTRA_APP_PACKAGE,host.getPackageName())
                    .putExtra(Settings.EXTRA_CHANNEL_ID,CHANNEL));
                return;
            }
        } catch(RuntimeException unavailable) { /* Fall back to the app page. */ }
        try {
            host.startActivity(new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                .putExtra(Settings.EXTRA_APP_PACKAGE,host.getPackageName()));
        } catch(RuntimeException unavailable) {host.toast(host.tr("请打开通知设置","Open notification settings"));}
    }
    private Notification notification(Ticket ticket) {
        boolean zh=ticket!=null && ticket.core.owner.zh;
        channel(this,zh);
        int icon=getResources().getIdentifier("transfer","drawable",getPackageName());
        if(icon==0)icon=android.R.drawable.stat_sys_download;
        int flags=PendingIntent.FLAG_UPDATE_CURRENT|PendingIntent.FLAG_IMMUTABLE;
        Intent open=new Intent(this,LinkActivity.class).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP);
        Notification.Builder b=new Notification.Builder(this,CHANNEL)
            .setSmallIcon(icon).setColor(0xff23c693)
            .setCategory(Notification.CATEGORY_PROGRESS)
            .setContentTitle(zh?"Codex · 本机对话":"Codex · On-device chat")
            .setContentText(zh?"正在接收回复，点按返回对话":"Exchanging data. Tap to open the conversation.")
            .setContentIntent(PendingIntent.getActivity(this,0,open,flags))
            .setVisibility(Notification.VISIBILITY_SECRET)
            .setUsesChronometer(true).setOnlyAlertOnce(true).setLocalOnly(true).setOngoing(true);
        if(ticket!=null) {
            Intent stop=new Intent(this,Stop.class).setData(ticket.id);
            b.addAction(new Notification.Action.Builder(null,zh?"停止":"Stop",
                PendingIntent.getBroadcast(this,0,stop,flags|PendingIntent.FLAG_ONE_SHOT)).build());
        }
        return b.build();
    }
    @Override public IBinder onBind(Intent intent) { return null; }
    @Override public int onStartCommand(Intent intent,int flags,int startId) {
        // Even a completion racing startForegroundService must finish the
        // platform handshake first. A cold process has no ticket to restore.
        live=this;
        Ticket ticket=current;
        try {
            Notification n=notification(ticket);
            if(Build.VERSION.SDK_INT>=29)startForeground(NOTICE,n,ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
            else startForeground(NOTICE,n);
            if(ticket==null)finishTransfer();
        } catch(RuntimeException denied) {
            current=null;
            finishTransfer();
        }
        return START_NOT_STICKY;
    }
    private void finishTransfer() {
        if(live==this)live=null;
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
    }
    @Override public void onTimeout(int startId,int type) {
        if(live==this && current!=null)cancel(current);
        else stopSelf(startId);
    }
    @Override public void onTaskRemoved(Intent intent) {
        if(live==this)cancel(current);
    }
    @Override public void onDestroy() {
        if(live==this){live=null;current=null;}
        super.onDestroy();
    }
}
