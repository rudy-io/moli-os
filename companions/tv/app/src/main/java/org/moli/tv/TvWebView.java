package org.moli.tv;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Color;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.service.dreams.DreamService;
import android.util.Log;
import android.view.ViewGroup;
import android.webkit.*;
import org.json.JSONArray;
import org.json.JSONObject;
import java.io.*;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicBoolean;

/** Local display with a GET-only, fixed-route data gateway. No command bridge. */
final class TvWebView extends WebView {
    private static final String HOST="moli-tv.invalid";
    private static final Set<String> API=Set.of("/api/plan","/api/home","/api/devices","/api/energy","/api/energy/series",
            "/api/weather/map","/api/weather/forecast","/api/weather/planes");
    private final Set<HttpURLConnection> active=ConcurrentHashMap.newKeySet();
    private volatile boolean closed;
    private boolean released;
    private final Config config;
    private final PhotoDisplay photos=new PhotoDisplay();
    private final NoticeFeed notices;
    private final PhotoSync photoSync;
    private final VoiceDelivery voiceDelivery=new VoiceDelivery();
    private final Handler ui=new Handler(Looper.getMainLooper());
    private final AtomicBoolean voicePosted=new AtomicBoolean();
    private final boolean voiceEnabled;
    private final boolean demo;
    TvWebView(Context context, Runnable onRendererStopped) throws Exception { this(context,onRendererStopped,false); }
    @SuppressLint("SetJavaScriptEnabled")
    TvWebView(Context context, Runnable onRendererStopped, boolean demo) throws Exception {
        super(context); this.demo=demo;config=demo?new Config(new JSONObject().put("baseUrl","http://example.invalid")):Config.load(context);
        boolean dream = context instanceof DreamService;
        VoiceEvents voice=dream?config.voice:new VoiceEvents(null);
        voiceEnabled=voice.enabled();
        photoSync=demo?null:PhotoSync.acquire(context);
        notices=demo?null:new NoticeFeed(config.base,voice,dream,this::onVoiceEvent,SystemClock::elapsedRealtime);
        setBackgroundColor(Color.rgb(13,16,22));
        getSettings().setJavaScriptEnabled(true);
        getSettings().setDomStorageEnabled(false);
        getSettings().setAllowFileAccess(false);
        getSettings().setAllowContentAccess(false);
        getSettings().setMediaPlaybackRequiresUserGesture(true);
        getSettings().setSupportMultipleWindows(false);
        setWebChromeClient(new WebChromeClient(){@Override public boolean onConsoleMessage(ConsoleMessage m){Log.i("MoliTvWeb",m.message()+" line "+m.lineNumber());return true;}});
        setWebViewClient(new WebViewClient(){
            @Override public boolean shouldOverrideUrlLoading(WebView v,WebResourceRequest r){return true;}
            @Override public WebResourceResponse shouldInterceptRequest(WebView v,WebResourceRequest r){return respond(r);}
            @Override public void onPageFinished(WebView v,String url){
                if(!closed&&url.startsWith("https://"+HOST+"/index.html")){voiceDelivery.ready(System.currentTimeMillis());postVoice();}
            }
            @Override public boolean onRenderProcessGone(WebView v,RenderProcessGoneDetail detail){release(false);Log.w("MoliTvWeb","Renderer stopped");onRendererStopped.run();return true;}
        });
        loadUrl("https://"+HOST+"/index.html?lang="+config.language+(demo?"&demo=1":""));
    }
    private void onVoiceEvent(JSONObject event){if(!closed&&voiceDelivery.offer(event))postVoice();}
    private void postVoice(){
        if(closed||!voiceDelivery.hasPending()||!voicePosted.compareAndSet(false,true))return;
        ui.post(()->{
            if(closed){voicePosted.set(false);return;}
            List<JSONObject> batch=voiceDelivery.take();
            if(batch.isEmpty()){voicePosted.set(false);postVoice();return;}
            String payload=JSONObject.quote(new JSONArray(batch).toString());
            // One in-flight evaluation, UI thread only; no interface callable from JavaScript.
            evaluateJavascript("(function(){if(typeof window.moliVoiceEvent==='function'){JSON.parse("+payload+").forEach(function(e){window.moliVoiceEvent(e);});}})()",ignored->{
                voicePosted.set(false);if(!closed)postVoice();
            });
        });
    }
    private WebResourceResponse response(String type,InputStream body){
        WebResourceResponse r=new WebResourceResponse(type,"UTF-8",body);
        r.setResponseHeaders(Map.of("Cache-Control","no-store","Content-Security-Policy","default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; font-src 'self'; object-src 'none'; frame-src 'none'"));return r;
    }
    private WebResourceResponse json(Object value){return response("application/json",new ByteArrayInputStream(value.toString().getBytes(StandardCharsets.UTF_8)));}
    private WebResourceResponse denied(int code){WebResourceResponse r=response("text/plain",new ByteArrayInputStream(new byte[0]));r.setStatusCodeAndReasonPhrase(code,"Unavailable");return r;}
    private WebResourceResponse respond(WebResourceRequest request){
        if(closed)return denied(503);Uri u=request.getUrl();String path=u.getPath();
        if(!"GET".equals(request.getMethod())||!"https".equals(u.getScheme())||!HOST.equals(u.getHost())||path==null)return denied(403);
        try {
            if(demo&&(path.startsWith("/api/")||path.endsWith(".json")||path.startsWith("/camera-")))return denied(403);
            if(path.equals("/notices.json"))return u.getQuery()==null?json(notices.snapshot()):denied(403);
            if(path.equals("/camera-feed.json")||path.startsWith("/camera-images/")){
                String route=CameraRoutes.path(u.getEncodedPath(),u.getEncodedQuery());
                if(config.cameraBase==null||route==null)return denied(403);
                boolean picture=path.startsWith("/camera-images/");
                HttpURLConnection c=(HttpURLConnection)new URL(config.cameraBase+route).openConnection();
                c.setConnectTimeout(2000);c.setReadTimeout(2500);c.setInstanceFollowRedirects(false);active.add(c);
                try{
                    if(closed||c.getResponseCode()!=200)return denied(503);
                    String type=c.getContentType();
                    if(type==null||!type.startsWith(picture?"image/jpeg":"application/json"))return denied(503);
                    try(InputStream in=c.getInputStream();ByteArrayOutputStream out=new ByteArrayOutputStream()){
                        byte[] buf=new byte[8192];int n;long until=System.nanoTime()+3_000_000_000L;
                        int limit=picture?2_097_152:16_384;
                        while((n=in.read(buf))!=-1){if(closed||System.nanoTime()>until||out.size()+n>limit)return denied(503);out.write(buf,0,n);}
                        return response(picture?"image/jpeg":"application/json",new ByteArrayInputStream(out.toByteArray()));
                    }
                }finally{active.remove(c);c.disconnect();}
            }
            boolean land=VoiceDataRoutes.landTile(path);
            if(API.contains(path)||land){
                String query=u.getQuery();if(query!=null&&!(path.equals("/api/energy/series")&&query.equals("step=hour")))return denied(403);
                HttpURLConnection c=(HttpURLConnection)new URL(config.base+path+(query==null?"":"?"+query)).openConnection();
                c.setConnectTimeout(3000);c.setReadTimeout(3000);c.setInstanceFollowRedirects(false);c.setRequestProperty("Accept",land?"image/png":"application/json");active.add(c);
                try{if(closed||c.getResponseCode()!=200)return denied(503);try(InputStream in=c.getInputStream();ByteArrayOutputStream out=new ByteArrayOutputStream()){
                    byte[] buf=new byte[8192];int n;long deadline=System.nanoTime()+4_000_000_000L;
                    while((n=in.read(buf))!=-1){if(closed||System.nanoTime()>deadline||out.size()+n>2_097_152)return denied(503);out.write(buf,0,n);}
                    return response(land?"image/png":"application/json",new ByteArrayInputStream(out.toByteArray()));
                }}finally{active.remove(c);c.disconnect();}
            }
            if(path.equals("/config.json")){
                JSONObject j=new JSONObject().put("powerMeter",config.meter);
                j.put("language",config.language);
                j.put("cameras",config.cameraBase!=null);
                j.put("voice",new JSONObject().put("enabled",voiceEnabled));
                if(config.energyGauge!=null)j.put("energyGauge",config.energyGauge);
                j.put("indoor",new JSONObject().put("device",config.indoorDevice).put("point",config.indoorPoint).put("label",config.indoorLabel));
                j.put("outdoor",new JSONObject().put("device",config.outdoorDevice).put("point",config.outdoorPoint).put("label",config.outdoorLabel));return json(j);
            }
            File photoDir=new File(getContext().getFilesDir(),"photos");
            if(path.equals("/photos.json")){
                JSONArray a=new JSONArray();for(String name:PhotoCatalog.read(photoDir,new File(getContext().getFilesDir(),"photo-feed.txt")))a.put("/photos/"+Uri.encode(name));return json(new JSONObject().put("photos",a));
            }
            if(path.startsWith("/photos/")){
                String name=path.substring(8);if(!isPhoto(name))return denied(404);File file=new File(photoDir,name);
                if(!file.getCanonicalFile().getParentFile().equals(photoDir.getCanonicalFile()))return denied(403);
                return response("image/png",new ByteArrayInputStream(photos.read(file)));
            }
            String name=path.substring(1);if(!name.matches("[a-zA-Z0-9_.-]+"))return denied(404);
            String type=name.endsWith(".js")?"application/javascript":name.endsWith(".css")?"text/css":name.endsWith(".woff2")?"font/woff2":"text/html";
            return response(type,getContext().getAssets().open("tv/"+name));
        }catch(Exception e){Log.w("MoliTvWeb","Read failed: "+path+" "+e.getClass().getSimpleName());return denied(503);}
    }
    private static boolean isPhoto(String name){return name.matches("(?i)[a-z0-9_.-]+\\.(jpg|jpeg|png)");}
    void release(){release(true);}
    private void release(boolean rendererAlive){if(released)return;released=true;closed=true;voiceDelivery.close();ui.removeCallbacksAndMessages(null);if(notices!=null)notices.close();if(photoSync!=null)photoSync.close();if(rendererAlive){evaluateJavascript("window.moliStop && window.moliStop()",null);stopLoading();onPause();}for(HttpURLConnection c:active)new Thread(c::disconnect,"moli-tv-close").start();if(getParent() instanceof ViewGroup)((ViewGroup)getParent()).removeView(this);removeAllViews();destroy();}
}
