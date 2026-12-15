package icu.demacia1314.codex;

import android.app.Activity;
import android.app.Application;
import android.content.res.Configuration;
import android.os.Bundle;
import android.os.Handler;
import android.util.Log;

// Compiled only into a disposable, unprivileged test application. Force the
// same callback order as an early boot overlay update, before ANY surface,
// then exercise replacement on both sides of the first rendered frame.
public final class LifecycleCheck extends Application implements Application.ActivityLifecycleCallbacks {
    private static final int[] DELAYS_MS = {0, 5, 160, 745, 2180};
    private int created, destroyed;
    private long stoppedAt, stoppedCpu;

    // Draw until Android pauses the surface. A pending redraw must not
    // leave the native loop spinning on the launcher.
    private void pulse(Activity a) {
        if(stoppedAt!=0 || a.isDestroyed() || a.isFinishing())return;
        LinkActivity.signal(8);
        new Handler(getMainLooper()).postDelayed(()->pulse(a),16);
    }

    // Exercise the real Java/Rust bridge without supplying a model, camera
    // or account. Require a visible soft keyboard, stable bounds and focus
    // restoration, then reopen once to catch stale dismiss callbacks.
    private static final class Keyboard implements Runnable {
        final LinkActivity activity;
        private final Handler handler;
        private int seq=1, phase, stable, last;
        Keyboard(LinkActivity activity) {
            this.activity=activity;
            handler=new Handler(activity.getMainLooper());
        }
        void start(){handler.postDelayed(this, 550);}
        private void editor(String op,int y){
            float d=activity.getResources().getDisplayMetrics().density;
            int w=activity.getWindow().getDecorView().getWidth();
            activity.bridge(op,"["+seq+",["+Math.round(w*.15f)+","+y+","+Math.round(w*.7f)+","+
                    Math.round(48*d)+"],\"Message "+seq+"\",\"Hint\"]");
        }
        @Override public void run() {
            if(activity.isFinishing() || activity.isDestroyed())return;
            try {
                org.json.JSONArray insets=new org.json.JSONArray(activity.bridge("insets",""));
                int full=activity.getWindow().getDecorView().getHeight();
                int bar=insets.getInt(3), ime=insets.getInt(4);
                int field=Math.round(60*activity.getResources().getDisplayMetrics().density);
                boolean focused=activity.hasWindowFocus();
                switch(phase) {
                    case 0:
                        if(focused && full>bar+field && ime==0){
                            editor("inlineStart",full-bar-field);
                            phase=1;
                        }
                        break;
                    case 1:
                        if(!focused && ime>bar+field && full-ime-field>=insets.getInt(1)){
                            last=ime;
                            editor("inlineMove", full-ime-field);
                            phase=2;
                        }
                        break;
                    case 2:
                        if(focused || ime==0)throw new AssertionError("IME dismissed after moving input");
                        if(last!=ime) {
                            last=ime;
                            editor("inlineMove", full-ime-field);
                            stable=0;
                        } else if(++stable>=6){
                            activity.bridge("inlineClose", Integer.toString(seq));
                            phase=3;
                        }
                        break;
                    case 3:
                        if(focused && ime==0){
                            if(seq==2){
                                Log.i("PocketLifecycle","keyboard ready "+activity.getPackageName());
                                return;
                            }
                            phase=0;
                            seq++;
                            stable=0;
                        }
                        break;
                }
            } catch(org.json.JSONException e){throw new AssertionError("Invalid inset data",e);}
            handler.postDelayed(this,95);
        }
    }
    private static boolean standalone(Activity activity) {
        return android.content.Intent.ACTION_MAIN.equals(activity.getIntent().getAction())
            || activity.getIntent().getBooleanExtra("coldStart",false)
            || activity.getIntent().getBooleanExtra("checkIme",false)
            || activity.getIntent().getBooleanExtra("checkIdle",false)
            || activity.getIntent().getBooleanExtra("checkVideo",false);
    }

    @Override public void onCreate() {
        super.onCreate();
        registerActivityLifecycleCallbacks(this);
    }

    @Override public void onActivityPostCreated(Activity activity, Bundle state) {
        if (standalone(activity)) return;
        created++;
        activity.onConfigurationChanged(new Configuration(activity.getResources().getConfiguration()));
    }

    @Override public void onActivityPostResumed(Activity activity) {
        if (standalone(activity)) return;
        final int n = created;
        new Handler(getMainLooper()).postDelayed(() -> {
            if (n != created || activity.isDestroyed()) return;
            if (n <= DELAYS_MS.length) {
                activity.recreate();
            } else if (destroyed == DELAYS_MS.length && n == destroyed + 1
                    && activity.hasWindowFocus() && !activity.isFinishing()) {
                Log.i("PocketLifecycle", "ready " + n + "/" + destroyed + " " + getPackageName());
            }
        }, n <= DELAYS_MS.length ? DELAYS_MS[n - 1] : 1300);
    }

    @Override public void onActivityDestroyed(Activity a) {
        if (a.isChangingConfigurations()) destroyed++;
    }
    @Override public void onActivityCreated(Activity a, Bundle state) {
        if(a.getIntent().getBooleanExtra("checkVideo",false)){
            new Thread(()->{
                try {MediaCheck.video(this);}
                catch(Throwable t){Log.e("PocketLifecycle","Video test failed",t);}
            },"media-check").start();
        }
    }
    @Override public void onActivityStarted(Activity a) {}
    @Override public void onActivityResumed(Activity a) {
        if(a.getIntent().getBooleanExtra("checkIme",false))new Keyboard((LinkActivity)a).start();
        if(!a.getIntent().getBooleanExtra("checkIdle",false))return;
        if(stoppedAt==0){
            pulse(a);
            return;
        }
        long used=android.os.Process.getElapsedCpuTime()-stoppedCpu;
        long elapsed=android.os.SystemClock.elapsedRealtime()-stoppedAt;
        new Handler(getMainLooper()).postDelayed(()->{
            if(a.hasWindowFocus() && !a.isDestroyed() && !a.isFinishing())
                Log.i("PocketLifecycle","idle cpu "+used+" ms in "+elapsed+" ms "+getPackageName());
        },1100);
    }
    @Override public void onActivityPaused(Activity a) {}
    @Override public void onActivityStopped(Activity a) {
        if(a.getIntent().getBooleanExtra("checkIdle",false)){
            stoppedCpu=android.os.Process.getElapsedCpuTime();
            stoppedAt=android.os.SystemClock.elapsedRealtime();
            Log.i("PocketLifecycle","idle started "+getPackageName());
        }
    }
    @Override public void onActivitySaveInstanceState(Activity a, Bundle state) {}
}
