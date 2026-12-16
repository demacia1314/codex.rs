package icu.demacia1314.codex;

import android.text.InputType;
import java.util.HashSet;
import org.json.*;
import static icu.demacia1314.codex.CatalogCheck.check;
import static icu.demacia1314.codex.CoreProcess.obj;

/** Run on Android without attaching an accessibility service. */
final class PhoneCheck {
    static void run()throws Exception{
        HashSet<String> names=new HashSet<>();
        JSONArray tools=PhoneAction.tools();
        for(int i=0;i<tools.length();i++){
            JSONObject tool=tools.getJSONObject(i);
            check(names.add(tool.getString("name")));
            check(!tool.getJSONObject("inputSchema").getBoolean("additionalProperties"));
        }
        check(names.size()==PhoneAction.values().length);
        check(PhoneAction.parse("phone_view",obj()).op==PhoneAction.VIEW);
        check(PhoneAction.parse("phone_back",obj()).op==PhoneAction.BACK);
        check(PhoneAction.parse("phone_home",obj()).op==PhoneAction.HOME);
        check(PhoneAction.parse("phone_home",obj("index",0))==null);
        check(PhoneAction.parse("phone_apps",obj()).op==PhoneAction.APPS);
        check("bili".equals(PhoneAction.parse("phone_apps",obj("query"," bili ")).query));
        check(PhoneAction.parse("phone_apps",obj("query","password"))==null);
        check(PhoneAction.parse("phone_apps",obj("query","a","extra",1))==null);
        check("tv.danmaku.bili".equals(PhoneAction.parse("phone_open_app",obj("package","tv.danmaku.bili")).query));
        check(PhoneAction.parse("phone_open_app",obj("package","com.android.settings"))==null);
        check(PhoneAction.parse("phone_open_app",obj("package","com.eg.android.AlipayGphone"))==null);
        check(PhoneAction.parse("phone_open_app",obj("package","bad package"))==null);
        check(!PhoneAction.protectedPackage("com.android.calculator2"));
        check(!PhoneAction.protectedPackage("com.miui.home"));
        check(PhoneAction.protectedPackage("com.android.systemui"));
        check(PhoneAction.protectedPackage("com.google.android.permissioncontroller"));
        check(PhoneAction.parse("phone_tap",obj("index",0)).op==PhoneAction.TAP);
        check(PhoneAction.parse("phone_hold",obj("index",19)).op==PhoneAction.HOLD);
        check(PhoneAction.parse("phone_scroll",obj("index",1)).op==PhoneAction.FORWARD);
        check(PhoneAction.parse("phone_scroll_back",obj("index",2)).op==PhoneAction.BACKWARD);
        check(PhoneAction.parse("phone_back",obj("index",0))==null);
        check(PhoneAction.parse("phone_search",obj("index",1,"query","音乐 2026")).op==PhoneAction.SEARCH);
        check(PhoneAction.parse("phone_search",obj("index",2,"query","Pixel","submit",true))==null);
        for(String invalid:new String[]{"","   ","x\u202eb","line\nfeed","\t","验证码","password","a".repeat(81)}){
            check(PhoneAction.parse("phone_search",obj("index",0,"query",invalid))==null);
        }
        for(Object index:new Object[]{-1,20,0.5,4294967296L,"0",true,JSONObject.NULL}){
            check(PhoneAction.parse("phone_tap",obj("index",index))==null);
        }
        check(PhoneAction.parse("phone_gesture",obj("index",0))==null);
        for(String hint:new String[]{"搜索","搜索歌曲","Search notes","Filter results","Find…"}){
            check(PhoneAction.searchField(hint,InputType.TYPE_CLASS_TEXT));
            check(!PhoneAction.searchField(hint,InputType.TYPE_CLASS_NUMBER));
            check(!PhoneAction.searchField(hint,InputType.TYPE_CLASS_PHONE));
            check(!PhoneAction.searchField(hint,InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_PASSWORD));
            check(!PhoneAction.searchField(hint,InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD));
            check(!PhoneAction.searchField(hint,InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD));
        }
        for(String hint:new String[]{"","Account","搜索登录密码","Send message","Filter credential","Search passwords","地址"}){
            check(!PhoneAction.searchField(hint,InputType.TYPE_CLASS_TEXT));
        }
        check("Blue tile".equals(PhoneAction.label("Blue\n\u202e   tile")));
        System.out.println("Phone controls passed. Schema, stale indices, input classes, hints, hidden characters and query restrictions.");
    }
}
