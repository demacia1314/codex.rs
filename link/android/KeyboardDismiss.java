package icu.demacia1314.codex;

import android.app.Activity;
import android.app.Dialog;
import android.graphics.Rect;
import android.os.Build;
import android.view.*;
import android.view.inputmethod.InputMethodManager;
import java.util.List;

/** Dismiss the keyboard before detaching the window acting as its animation
 *  target. Otherwise the last secure IME layer can obscure the native surface.
 *  A physical keyboard or an already hidden IME needs no delay. */
final class KeyboardDismiss {
    private final Activity host;
    private final Dialog dialog;
    private final View decor;
    private boolean closing, keepOpen;
    private Runnable after;
    private final Runnable finish=this::finish;

    KeyboardDismiss(Activity host,Dialog dialog) {
        this.host=host;
        this.dialog=dialog;
        decor=dialog.getWindow().getDecorView();
    }

    boolean closing(){return closing;}
    void close(Runnable next) {change(false,next);}
    void hide(Runnable next) {change(true,next);}
    private void change(boolean stay,Runnable next) {
        if(closing || !dialog.isShowing())return;
        closing=true;keepOpen=stay;
        after=next;
        if(host.isDestroyed() || host.isFinishing() || !decor.isAttachedToWindow()) {
            after=null;
            finish();
            return;
        }
        View focus=dialog.getCurrentFocus();
        WindowInsets insets=decor.getRootWindowInsets();
        boolean visible;
        if(Build.VERSION.SDK_INT>=30)visible=insets!=null && insets.isVisible(WindowInsets.Type.ime());
        else {
            Rect frame=new Rect();
            decor.getWindowVisibleDisplayFrame(frame);
            visible=host.getResources().getDisplayMetrics().heightPixels-frame.bottom
                >120*host.getResources().getDisplayMetrics().density;
        }
        if(!visible) {finish();return;}
        if(Build.VERSION.SDK_INT>=30)waitForAnimation();
        // Some floating and third-party keyboards never send an end callback.
        decor.postDelayed(finish,Build.VERSION.SDK_INT>=30?480:270);
        InputMethodManager ime=host.getSystemService(InputMethodManager.class);
        if(ime!=null)ime.hideSoftInputFromWindow(decor.getWindowToken(),0);
        if(focus!=null)focus.clearFocus();
    }

    private void waitForAnimation() {
        decor.setWindowInsetsAnimationCallback(new WindowInsetsAnimation.Callback(
                WindowInsetsAnimation.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE) {
            @Override public WindowInsets onProgress(WindowInsets current,List<WindowInsetsAnimation> running) {
                return current;
            }
            @Override public void onEnd(WindowInsetsAnimation anim) {
                if((anim.getTypeMask()&WindowInsets.Type.ime())==0)return;
                WindowInsets insets=decor.getRootWindowInsets();
                if(insets!=null && !insets.isVisible(WindowInsets.Type.ime()))decor.postOnAnimation(finish);
            }
        });
    }

    private void finish() {
        decor.removeCallbacks(finish);
        if(!closing || !dialog.isShowing())return;
        Runnable next=after;
        after=null;
        if(keepOpen && next!=null){
            closing=false;
            if(Build.VERSION.SDK_INT>=30)decor.setWindowInsetsAnimationCallback(null);
        }else dialog.dismiss();
        if(host.isDestroyed() || host.isFinishing())return;
        View parent=host.getWindow().getDecorView();
        parent.requestApplyInsets();
        parent.postOnAnimation(()->{if(!host.isDestroyed())LinkActivity.signal(0);});
        if(next!=null)next.run();
    }
}
