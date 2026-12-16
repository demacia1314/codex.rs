package icu.demacia1314.codex;

import android.accessibilityservice.AccessibilityService;
import android.app.KeyguardManager;
import android.content.*;
import android.graphics.*;
import android.graphics.drawable.GradientDrawable;
import android.os.*;
import android.view.*;
import android.view.accessibility.*;
import android.widget.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.function.LongConsumer;
import org.json.*;
import static icu.demacia1314.codex.CoreProcess.obj;

/** Local, one-shot requests. No event logging, coordinates or remote IPC. */
public final class PhoneUse extends AccessibilityService {
    private static volatile PhoneUse service;
    private static java.lang.ref.WeakReference<CoreHost> pending=new java.lang.ref.WeakReference<>(null);
    static boolean bound() {return service!=null;}
    static void observe(CoreHost host) {pending=new java.lang.ref.WeakReference<>(host);}
    static void forget(CoreHost host) {if(pending.get()==host)pending.clear();}
    private volatile CoreHost owner;
    private WindowManager wm;
    private WindowManager.LayoutParams params;
    private LinearLayout hud;
    private CoreProcess target;
    private Object requestId;
    private TextView island;
    private String activity="";
    // Walking another process's accessibility tree can take several Binder
    // calls per control. Keep them off the main looper, with at most one
    // pending read, no polling and no worker thread kept alive when idle.
    private final ThreadPoolExecutor reader=new ThreadPoolExecutor(0,1,12,TimeUnit.SECONDS,
        new ArrayBlockingQueue<>(1),r->new Thread(r,"Phone preview"));
    private volatile long inspection;
    private void inspectAsync(LongConsumer work) {
        long ticket=++inspection;
        try {
            reader.execute(()->{
                if(inspection!=ticket)return;
                try {work.accept(ticket);}
                catch(RuntimeException changed){complete(ticket,false,"Screen changed");}
            });
        } catch(RejectedExecutionException closed){finish(false,"Preview unavailable");}
    }
    private void deliver(long ticket,Runnable action) {
        handler.post(()->{
            if(inspection==ticket && target!=null && owner!=null)action.run();
        });
    }
    private void complete(long ticket,boolean ok,String result) {
        deliver(ticket,()->finish(ok,result));
    }
    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Runnable timeout = () -> finish(false,"[PHONE_TIMEOUT] Switch to the target app and try again.");
    private String viewedApp;
    private boolean expanded;
    static JSONArray tools() throws JSONException {return PhoneAction.tools();}
    @Override protected void onServiceConnected() {
        wm=getSystemService(WindowManager.class);
        service=this;
        CoreHost ready=pending.get();
        if(ready!=null)ready.refreshPhone();
    }
    @Override public void onAccessibilityEvent(AccessibilityEvent event) {}
    @Override public void onInterrupt() { if(owner!=null) owner.disablePhone(); }
    private void unbindOwner() {
        if(owner!=null)owner.disablePhone();
        if(service==this)service=null;
        CoreHost ready=pending.get();
        if(ready!=null)ready.refreshPhone();
    }
    @Override public boolean onUnbind(Intent intent) {
        unbindOwner();
        return super.onUnbind(intent);
    }
    @Override public void onDestroy() {
        unbindOwner();
        reader.shutdownNow();
        super.onDestroy();
    }
    static boolean active(CoreHost a) {
        PhoneUse current=service;
        return current!=null && current.owner==a;
    }
    static boolean attach(CoreHost a) {
        if(service==null) return false;
        if(active(a)) return true;
        if(service.owner!=null) service.owner.disablePhone();
        service.owner=a;
        service.show();
        return active(a);
    }
    static void detach(CoreHost a) {
        if(!active(a)) return;
        PhoneUse s=service;
        s.finish(false,"Phone Use disabled");
        s.remove();
        s.owner=null; s.viewedApp=null; s.last=null;
    }
    static void cancel(CoreHost a) {
        if(active(a)) {
            service.finish(false,"Cancelled");
            service.viewedApp=null; service.last=null;
        }
    }
    static void busy(CoreHost a,boolean busy) {
        if(active(a) && service.target==null) {
            if(!busy) {service.viewedApp=null;service.last=null;}
            service.draw();
        }
    }
    static void request(CoreHost a,CoreProcess core,Object id,JSONObject p) {
        if(!active(a) || service.target!=null) {
            core.reply(id,false,"[PHONE_DISABLED] Open Me > Settings > Phone Use and enable Full Access."); return;
        }
        service.ask(core,id,p);
    }
    private int dp(int n) {return Math.round(getResources().getDisplayMetrics().density*n);}
    private String tr(String cn,String en) {return owner.tr(cn,en);}
    // Store the orb centre in the usable display, independently of the
    // expanded controls and keyboard.
    private float dockX=.912f, dockY=.29f;
    private int keyboard;
    private int areaWidth,areaHeight,minX,maxX,minY,maxY,orbOffset;
    private boolean right;
    private boolean light;
    static void insets(CoreHost a,int height) {
        if(!active(a) || service.keyboard==height)return;
        service.keyboard=height;
        if(service.target==null)service.position(false);
    }
    static void theme(CoreHost a) {
        if(active(a) && service.target==null)service.draw();
    }
    @Override public void onConfigurationChanged(android.content.res.Configuration config) {
        super.onConfigurationChanged(config);
        if(hud!=null && owner!=null) {
            if(target!=null) finish(false,"Display changed");
            else position(false);
        }
    }
    private void area() {
        android.util.DisplayMetrics m=getResources().getDisplayMetrics();
        areaWidth=m.widthPixels;
        areaHeight=m.heightPixels;
        if(Build.VERSION.SDK_INT>=30) {
            try {
                WindowMetrics metrics=wm.getCurrentWindowMetrics();
                Insets bars=metrics.getWindowInsets().getInsetsIgnoringVisibility(
                    WindowInsets.Type.systemBars()|WindowInsets.Type.displayCutout());
                Rect b=metrics.getBounds();
                areaWidth=b.width()-bars.left-bars.right;
                areaHeight=b.height()-bars.top-bars.bottom;
            } catch(RuntimeException unavailable) { /* use display metrics */ }
        }
        areaWidth=Math.max(1,areaWidth);
        areaHeight=Math.max(1,areaHeight);
    }
    private static int bound(int lower,int n,int upper) {
        return Math.max(lower,Math.min(n,upper));
    }
    private void position(boolean panel) {
        if(hud==null || owner==null)return;
        area();
        int margin=dp(6);
        int maxW=Math.max(1,areaWidth-2*margin);
        hud.measure(View.MeasureSpec.makeMeasureSpec(maxW,View.MeasureSpec.AT_MOST),
            View.MeasureSpec.makeMeasureSpec(areaHeight,View.MeasureSpec.AT_MOST));
        int w=hud.getMeasuredWidth(),h=hud.getMeasuredHeight();
        minX=minY=margin;
        maxX=Math.max(minX,areaWidth-w-margin);
        int bottom=areaHeight-margin;
        // Keep the composer, attachment tray and send button reachable as
        // Android pans its IME. Hiding it restores the user's dock point.
        if(!panel && keyboard>0)bottom=Math.min(bottom,areaHeight-keyboard-dp(132));
        maxY=Math.max(minY,bottom-h);
        orbOffset=right?w-dp(23):dp(23);
        params.x=panel?(areaWidth-w)/2:bound(minX,Math.round(dockX*areaWidth)-orbOffset,maxX);
        params.y=panel?dp(12):bound(minY,Math.round(dockY*areaHeight)-h/2,maxY);
        wm.updateViewLayout(hud,params);
    }
    private void surface(boolean panel) {
        light=owner.lightMode();
        GradientDrawable surface=new GradientDrawable();
        surface.setColor(light?0xffffffff:0xff0d1015);
        surface.setCornerRadius(dp(panel?4:24));
        surface.setStroke(dp(1),light?0xff00785a:0xff35ed96);
        hud.setBackground(surface);
    }
    private void show() {
        hud=new LinearLayout(this);
        hud.setGravity(Gravity.CENTER);
        hud.setElevation(dp(7));
        keyboard=0;
        expanded=false;
        params=new WindowManager.LayoutParams(-2,-2,WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE,
            PixelFormat.TRANSLUCENT);
        params.gravity=Gravity.TOP|Gravity.LEFT;
        params.softInputMode=WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING;
        try {
            wm.addView(hud,params);
            island=new TextView(this);
            island.setTextColor(0xff35ed96);
            island.setTextSize(13);
            island.setGravity(Gravity.CENTER);
            island.setPadding(dp(16),0,dp(16),0);
            island.setFilterTouchesWhenObscured(true);
            island.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            GradientDrawable bg=new GradientDrawable();
            bg.setColor(0xf20d1015);
            bg.setStroke(dp(1),0xff262f3d);
            bg.setCornerRadius(dp(4));
            island.setBackground(bg);
            island.setVisibility(View.GONE);
            island.setOnClickListener(v->stopNow());
            WindowManager.LayoutParams top=new WindowManager.LayoutParams(-2,dp(44),
                WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE,PixelFormat.TRANSLUCENT);
            top.gravity=Gravity.TOP|Gravity.CENTER_HORIZONTAL;
            top.y=dp(4);
            if(Build.VERSION.SDK_INT>=30){
                try{top.y+=wm.getCurrentWindowMetrics().getWindowInsets().getInsetsIgnoringVisibility(
                    WindowInsets.Type.statusBars()|WindowInsets.Type.displayCutout()).top;}
                catch(RuntimeException unavailable){}
            }
            wm.addView(island,top);
            draw();
        }
        catch(RuntimeException unavailable) {
            remove();owner=null;
            CoreHost previous=pending.get();
            if(previous!=null)previous.phoneOverlayFailed();
        }
    }
    private void remove() {
        handler.removeCallbacks(timeout);
        if(hud!=null) {
            hud.animate().cancel();
            try { if(hud.isAttachedToWindow())wm.removeViewImmediate(hud); }
            catch(RuntimeException ignored) { /* Display or service already disconnected. */ }
        }
        hud=null;
        if(island!=null){
            try{if(island.isAttachedToWindow())wm.removeViewImmediate(island);}
            catch(RuntimeException disconnected){}
            island=null;
        }
    }
    private TextView label(String text,int color,Runnable choose) {
        TextView v=new TextView(this);
        v.setText(text); v.setTextSize(14); v.setTextColor(color);
        if(owner instanceof LinkActivity)v.setTypeface(((LinkActivity)owner).appFont());
        v.setMinHeight(dp(46)); v.setMinWidth(dp(46));
        v.setGravity(Gravity.CENTER); v.setPadding(dp(10),dp(3),dp(10),dp(3));
        if(choose!=null) {
            v.setFilterTouchesWhenObscured(true);
            v.setSingleLine();
            v.setMinHeight(dp(46));
            v.setBackground(new android.graphics.drawable.RippleDrawable(
                android.content.res.ColorStateList.valueOf((color&0x00ffffff)|0x27000000),null,null));
            v.setOnClickListener(button -> {if(owner!=null && button.isAttachedToWindow())choose.run();});
        }
        hud.addView(v);
        return v;
    }
    private void animateIn() {
        hud.animate().cancel();
        hud.setScaleX(1);hud.setScaleY(1);
        if(!android.animation.ValueAnimator.areAnimatorsEnabled())return;
        hud.setScaleX(.94f); hud.setScaleY(.94f);
        hud.animate().scaleX(1).scaleY(1).setDuration(210)
            .setInterpolator(new android.view.animation.OvershootInterpolator(.7f)).start();
    }
    // Draw the terminal mark on the pixel grid. An idle orb has no timer.
    private final class Orb extends View {
        final Paint paint=new Paint();
        private final boolean busy=owner.running();
        private final boolean animate=busy && android.animation.ValueAnimator.areAnimatorsEnabled();
        Orb() {
            super(PhoneUse.this);
            setContentDescription(tr("悬浮球","Floating controls"));
            setFilterTouchesWhenObscured(true);
            setOnClickListener(v->{expanded=!expanded;PhoneUse.this.draw();});
            setOnTouchListener(new Drag());
        }
        @Override protected void onDraw(Canvas c) {
            int unit=Math.max(1,Math.round(getWidth()/19f));
            c.save();
            c.translate((getWidth()-10*unit)/2f,(getHeight()-9*unit)/2f);
            c.scale(unit,unit);
            paint.setColor(light?0xff00785a:0xff35ed96);
            for(int i=0;i<7;i++) {
                int x=4-Math.abs(i-3);
                c.drawRect(x,i+1,x+2,i+2,paint);
            }
            paint.setColor(light?0xff5550ae:0xffbeacff);
            if(!busy)c.drawRect(6,7,10,8,paint);
            else {
                float t=animate?SystemClock.uptimeMillis()*.008f:0;
                for(int i=0;i<3;i++) {
                    int top=4+Math.round(2*(float)Math.sin(t+i*2));
                    c.drawRect(6+2*i,top,7+2*i,8,paint);
                }
                if(animate)postInvalidateDelayed(50);
            }
            c.restore();
        }
    }
    private final class Drag implements View.OnTouchListener {
        float x,y;
        int startX,startY;
        boolean moved;
        public boolean onTouch(View v,MotionEvent e) {
            if(hud==null)return false;
            switch(e.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    x=e.getRawX(); y=e.getRawY(); startX=params.x; startY=params.y; moved=false;
                    return true;
                case MotionEvent.ACTION_UP:
                case MotionEvent.ACTION_MOVE:
                    float dx=e.getRawX()-x, dy=e.getRawY()-y;
                    if(Math.abs(dx)+Math.abs(dy)>dp(6))moved=true;
                    if(moved) {
                        int nx=bound(minX,startX+Math.round(dx),maxX);
                        int ny=bound(minY,startY+Math.round(dy),maxY);
                        if(nx!=params.x || ny!=params.y) {
                            params.x=nx;
                            params.y=ny;
                            dockX=(nx+orbOffset)/(float)areaWidth;
                            dockY=(ny+hud.getHeight()/2f)/areaHeight;
                            wm.updateViewLayout(hud,params);
                        }
                    }
                    if(!moved && e.getActionMasked()==MotionEvent.ACTION_UP)v.performClick();
                    return true;
                default:return true;
            }
        }
    }
    private void stopNow(){
        if(owner==null)return;
        owner.stopTask();
        cancel(owner);
    }
    private void updateIsland(){
        if(island==null || owner==null)return;
        island.setVisibility(owner.running() || target!=null?View.VISIBLE:View.GONE);
        island.setText("Codex  ·  "+(activity.isEmpty()?tr("运行中","Working"):activity)+tr("  ■ 停止","  ■ Stop"));
    }
    private void draw() {
        updateIsland();
        if(hud==null || owner==null) return;
        hud.removeAllViews();
        params.flags &= ~WindowManager.LayoutParams.FLAG_SECURE;
        hud.setOrientation(LinearLayout.HORIZONTAL);
        surface(false);
        right=dockX>=.5f;
        if(!right)hud.addView(new Orb(),dp(46),dp(46));
        if(expanded) {
            label("Codex",light?0xff141926:0xfff0f4f8,()->startActivity(new Intent(this,LinkActivity.class)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK|Intent.FLAG_ACTIVITY_REORDER_TO_FRONT)));
            if(owner.running())label(tr("停止","Stop"),light?0xffc42548:0xffff6b84,this::stopNow);
            label(tr("关闭","Off"),light?0xff9a5800:0xffffc857,owner::disablePhone);
        }
        if(right)hud.addView(new Orb(),dp(46),dp(46));
        position(false);
        animateIn();
    }
    private static boolean sensitive(AccessibilityNodeInfo node) {
        return node.isPassword() || (Build.VERSION.SDK_INT>=34 && node.isAccessibilityDataSensitive());
    }
    private static String labelOf(AccessibilityNodeInfo node) {
        CharSequence label=node.getContentDescription();
        if(label==null)label=node.getText();
        return PhoneAction.label(label);
    }
    private static String emptySearch(AccessibilityNodeInfo node){
        if(!node.isEditable() || !node.getActionList().contains(
                AccessibilityNodeInfo.AccessibilityAction.ACTION_SET_TEXT))return "";
        CharSequence hint=node.getHintText();
        String name=PhoneAction.label(hint);
        if(!PhoneAction.searchField(name,node.getInputType()))return "";
        // Some providers put the hint in text. Only accept this exact case,
        // never clear or return an existing query, selection or draft.
        CharSequence text=node.getText();
        if(text!=null && text.length()!=0 && (!node.isShowingHintText() ||
                !android.text.TextUtils.equals(hint,text)))return "";
        return name;
    }
    // Node identity alone is insufficient. Validate its actions and position again.
    private static final class Control {
        final AccessibilityNodeInfo node;
        final String name,kind;
        final Rect bounds=new Rect();
        final boolean checked;
        final int inputType;
        final EnumSet<PhoneAction> actions=EnumSet.noneOf(PhoneAction.class);
        Control(AccessibilityNodeInfo n,String text) {
            node=n;name=text;
            kind=String.valueOf(n.getClassName());
            inputType=n.getInputType();
            checked=n.isChecked();
            n.getBoundsInScreen(bounds);
            if(n.isEditable()){
                if(!text.isEmpty())actions.add(PhoneAction.SEARCH);
                return;
            }
            List<AccessibilityNodeInfo.AccessibilityAction> allowed=n.getActionList();
            if(!name.isEmpty() && n.isClickable() && allowed.contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_CLICK))actions.add(PhoneAction.TAP);
            if(!name.isEmpty() && n.isLongClickable() && allowed.contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_LONG_CLICK))actions.add(PhoneAction.HOLD);
            if(n.isScrollable()){
                if(allowed.contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_FORWARD))actions.add(PhoneAction.FORWARD);
                if(allowed.contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_BACKWARD))actions.add(PhoneAction.BACKWARD);
            }
        }
        String summary(int index){
            StringBuilder row=new StringBuilder().append(index).append(" [");
            for(PhoneAction action:actions){
                if(row.charAt(row.length()-1)!='[')row.append(',');
                row.append(action.name.substring("phone_".length()));
            }
            return row.append("] ").append(name).toString();
        }
        boolean same(Control next) {
            return node.equals(next.node) && name.equals(next.name) && kind.equals(next.kind)
                && bounds.equals(next.bounds) && actions.equals(next.actions)
                && inputType==next.inputType && checked==next.checked;
        }
        boolean ready(String pkg,int window,PhoneAction action) {
            if(!actions.contains(action) || !node.refresh() || !node.isEnabled() ||
                !node.isVisibleToUser() || sensitive(node) || node.isEditable()!=(action==PhoneAction.SEARCH) ||
                !pkg.contentEquals(String.valueOf(node.getPackageName())) || node.getWindowId()!=window) return false;
            return same(new Control(node,node.isEditable()?emptySearch(node):labelOf(node)));
        }
        boolean perform(PhoneAction.Request request) {
            switch(request.op){
                case TAP:return node.performAction(AccessibilityNodeInfo.ACTION_CLICK);
                case HOLD:return node.performAction(AccessibilityNodeInfo.ACTION_LONG_CLICK);
                case FORWARD:return node.performAction(AccessibilityNodeInfo.ACTION_SCROLL_FORWARD);
                case BACKWARD:return node.performAction(AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD);
                case SEARCH:
                    Bundle args=new Bundle();
                    args.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE,request.query);
                    return node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT,args);
                default:return false;
            }
        }
    }
    private static class Screen {
        String pkg,description;
        int window;
        final ArrayList<Control> controls=new ArrayList<>();
        boolean same(Screen other) {
            if(other==null || !pkg.equals(other.pkg) || window!=other.window ||
                controls.size()!=other.controls.size() || !description.equals(other.description))return false;
            for(int i=0;i<controls.size();i++)if(!controls.get(i).same(other.controls.get(i)))return false;
            return true;
        }
    }
    private Screen last;
    private volatile String inspectionError;
    private Screen unavailable(String code){inspectionError=code;return null;}
    private Screen screen(long ticket) {
        // Let transient focus changes while switching apps settle.
        // Retry only reads. Never replay a gesture on a changed screen.
        for(int attempt=0;attempt<3 && ticket==inspection;attempt++){
            inspectionError="[PHONE_STALE] Refresh the app preview.";
            if(attempt!=0)SystemClock.sleep(120);
            try{
                Screen s=inspect(ticket);
                if(s!=null || !inspectionError.startsWith("[PHONE_STALE]"))return s;
            }catch(RuntimeException changed){ /* stale accessibility node */ }
        }
        return null;
    }
    private boolean unlocked() {
        return !getSystemService(KeyguardManager.class).isDeviceLocked()
            && getSystemService(PowerManager.class).isInteractive();
    }
    private Screen inspect(long ticket) {
        if (!unlocked()) return unavailable("[PHONE_LOCKED] Unlock the phone first.");
        boolean fresh=Build.VERSION.SDK_INT>=34 && clearCache();
        AccessibilityNodeInfo root=getRootInActiveWindow();
        if(root==null || !root.refresh() || root.getPackageName()==null) return null;
        Screen s=new Screen();
        s.pkg=root.getPackageName().toString();
        if(s.pkg.equals(getPackageName()))return unavailable("[PHONE_FOREGROUND] Switch to the target app before previewing.");
        if (s.pkg.startsWith("com.android.") ||
            s.pkg.equals("android") || s.pkg.matches("(?i).*(permission|settings|systemui|installer|keystore|auth|bank|wallet|passwor|pay|credential|security|keyguard|launcher).*")) return unavailable("[PHONE_PRIVATE] Protected app. Choose a different app.");
        s.window=root.getWindowId();
        ArrayDeque<AccessibilityNodeInfo> nodes=new ArrayDeque<>();
        nodes.add(root);
        StringBuilder list=new StringBuilder();
        int seen=0;
        while(!nodes.isEmpty()) {
            if(ticket!=inspection)return null;
            if(++seen>1600)return unavailable("[PHONE_COMPLEX] Too many controls. Open a simpler screen.");
            AccessibilityNodeInfo node=nodes.removeFirst();
            if(!node.isVisibleToUser()) continue;
            if(sensitive(node))return unavailable("[PHONE_PRIVATE] Sensitive screen. Choose another screen.");
            if(node.isEnabled() && (node.isEditable() || node.isClickable() ||
                    node.isLongClickable() || node.isScrollable()) && s.controls.size()<20) {
                if(!fresh && (!node.refresh() || !node.isEnabled() ||
                    sensitive(node) || !node.isVisibleToUser()))return null;
                String name=node.isEditable()?emptySearch(node):labelOf(node);
                if(PhoneAction.privateLabel(name))return unavailable("[PHONE_PRIVATE] Sensitive controls cannot be shared.");
                if(name.length()<=55){
                    Control control=new Control(node,name);
                    if(!control.actions.isEmpty()){
                        list.append(control.summary(s.controls.size())).append('\n');
                        s.controls.add(control);
                    }
                }
            }
            if(node.isEditable())continue;
            if(node.getChildCount()>1600-seen-nodes.size())return unavailable("[PHONE_COMPLEX] Too many controls. Open a simpler screen.");
            for(int i=0;i<node.getChildCount();i++) {
                if(ticket!=inspection)return null;
                AccessibilityNodeInfo c=node.getChild(i);
                if(c!=null) nodes.add(c);
            }
        }
        s.description=list.toString();
        return s;
    }
    private void finish(boolean ok,String result) {
        if(target==null) return;
        inspection++;
        reader.getQueue().clear();
        if(!ok) {last=null; viewedApp=null;}
        handler.removeCallbacks(timeout);
        CoreProcess c=target;target=null;
        if(!ok && owner!=null && result.startsWith("[PHONE_")) {
            String code=result.split(" ",2)[0];
            String hint;
            switch(code){
                case "[PHONE_FOREGROUND]":hint="请先切到目标应用再预览";break;
                case "[PHONE_LOCKED]":hint="请先解锁手机";break;
                case "[PHONE_PRIVATE]":hint="当前页面涉及隐私，无法操作";break;
                case "[PHONE_COMPLEX]":hint="当前页面控件过多";break;
                default:hint="请重新预览并选择可用操作";
            }
            owner.toast(tr(code+" "+hint,result));
        }
        c.reply(requestId,ok,result);
        requestId=null;
        activity="";updateIsland();
    }
    private void ask(CoreProcess core,Object id,JSONObject p) {
        target=core;requestId=id;
        handler.postDelayed(timeout,60000);
        PhoneAction.Request request=PhoneAction.parse(p.optString("tool"),p.optJSONObject("arguments"));
        if(request==null){finish(false,"[PHONE_ACTION] Unsupported phone action.");return;}
        if(request.op==PhoneAction.VIEW)last=null;
        activity=title(request.op);
        updateIsland();
        preview(request);
    }
    private String title(PhoneAction op) {
        switch(op) {
            case VIEW:return tr("分享给模型","Share with model");
            case TAP:return tr("点击","Tap");
            case HOLD:return tr("长按","Long press");
            case SEARCH:return tr("填入搜索框","Fill search");
            case FORWARD:return tr("向前滚动","Scroll forward");
            case BACKWARD:return tr("反向滚动","Scroll backward");
            case BACK:return tr("返回","Back");
            default:throw new IllegalArgumentException("Unknown action");
        }
    }
    private void preview(PhoneAction.Request request) {
        inspectAsync(ticket->{
            Screen s=screen(ticket);
            deliver(ticket,()->present(request,s));
        });
    }
    private void present(PhoneAction.Request request,Screen s) {
        PhoneAction op=request.op;
        int index=request.index;
        boolean view=op==PhoneAction.VIEW;
        if(s==null && view && inspectionError.startsWith("[PHONE_FOREGROUND]")){
            activity=tr("切到目标应用","Switch apps");
            updateIsland();
            long ticket=inspection;
            handler.postDelayed(()->{if(ticket==inspection && target!=null)preview(request);},450);
            return;
        }
        if(s==null){finish(false,inspectionError);return;}
        if(!view && (!s.same(last) || !s.pkg.equals(viewedApp))){
            finish(false,"[PHONE_STALE] Request phone_view again before this action.");return;
        }
        if((op.indexed() && (index<0 || index>=s.controls.size() ||
                !s.controls.get(index).actions.contains(op)))) {
            finish(false,"[PHONE_ACTION] Use a supported action and index from phone_view."); return;
        }
        activity=title(op);
        updateIsland();
        inspectAsync(ticket->perform(ticket,request,s));
    }
    // Refresh and dispatch can also block on the foreground app. Do not
    // hold the service looper while it responds. A stop, screen rotation,
    // task change or timeout invalidates both the operation and its reply.
    private void perform(long ticket,PhoneAction.Request request,Screen reviewed) {
        PhoneAction op=request.op;
        Screen now=screen(ticket);
        if(inspection!=ticket)return;
        if(now==null){complete(ticket,false,inspectionError);return;}
        if(!reviewed.same(now)){complete(ticket,false,"Screen changed");return;}
        Control control=op.indexed()?now.controls.get(request.index):null;
        if(control!=null && !control.ready(now.pkg,now.window,op)){
            complete(ticket,false,"Control changed");return;
        }
        AccessibilityNodeInfo root=getRootInActiveWindow();
        if(!unlocked() || root==null || root.getWindowId()!=now.window
                || !now.pkg.equals(String.valueOf(root.getPackageName()))){
            complete(ticket,false,"Screen changed");return;
        }
        if(inspection!=ticket)return;
        if(op==PhoneAction.VIEW){
            deliver(ticket,()->{
                last=now;viewedApp=now.pkg;
                finish(true,now.pkg+"\n"+now.description);
            });
            return;
        }
        boolean ok=op==PhoneAction.BACK?performGlobalAction(GLOBAL_ACTION_BACK):control.perform(request);
        deliver(ticket,()->{
            last=null;viewedApp=null;
            finish(ok,"[PHONE_ACTION] "+(ok?"Done. Request phone_view before another action.":"Action unavailable. Request phone_view to refresh."));
        });
    }
}
