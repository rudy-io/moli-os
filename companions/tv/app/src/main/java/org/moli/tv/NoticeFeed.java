package org.moli.tv;

import org.json.JSONArray;
import org.json.JSONObject;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.ArrayDeque;
import java.util.function.Consumer;
import java.util.function.LongSupplier;

/** One read-only SSE receiver for notices and allowlisted voice events. */
final class NoticeFeed {
    private final String base;
    private final VoiceEvents voice;
    private final boolean mascotEnabled;
    private final Consumer<JSONObject> listener;
    private final LongSupplier elapsed;
    private final ArrayDeque<JSONObject> notices=new ArrayDeque<>();
    private final Thread worker;
    private volatile boolean closed,connected;
    private volatile HttpURLConnection connection;
    NoticeFeed(String base, VoiceEvents voice, boolean mascotEnabled, Consumer<JSONObject> listener, LongSupplier elapsed) {
        this.base=base;this.voice=voice;this.mascotEnabled=mascotEnabled;this.listener=listener;this.elapsed=elapsed;
        worker=new Thread(this::run,"moli-tv-events");worker.setDaemon(true);worker.start();
    }
    synchronized JSONObject snapshot() throws Exception {
        long now=System.currentTimeMillis();notices.removeIf(n->now-n.optLong("ts")>=600000);
        return new JSONObject().put("connected",connected).put("notices",new JSONArray(notices));
    }
    private void emit(JSONObject value){if(!closed&&value!=null)listener.accept(value);}
    private void accept(SseFrames.Frame frame){
        if(closed)return;
        try{JSONObject event=new JSONObject(frame.data);long now=System.currentTimeMillis(),arrived=elapsed.getAsLong();
            if(frame.event.equals("snapshot")){if(mascotEnabled)emit(MascotEvents.reset(now,arrived));for(JSONObject safe:voice.snapshot(event,now,arrived))emit(safe);}
            else if("notice".equals(event.optString("type")))acceptNotice(event);
            else if(event.optString("type").startsWith("mascot_")){if(mascotEnabled)emit(MascotEvents.event(event,now,arrived));}
            else emit(voice.event(event,now,arrived));
        }catch(Exception ignored){/* An unrelated or malformed event cannot stop the feed. */}
    }
    private synchronized void acceptNotice(JSONObject event) throws Exception {
            JSONObject n=event.optJSONObject("notice");if(n==null||(!n.isNull("to"))||!(n.opt("message") instanceof String)||!(n.opt("ts") instanceof Number))return;
            String message=n.getString("message");long ts=n.getLong("ts"),now=System.currentTimeMillis();
            if(message.trim().isEmpty()||message.length()>8192||ts>now+30000||now-ts>=600000)return;
            JSONObject safe=new JSONObject().put("message",message).put("ts",ts);
            for(String key:new String[]{"title","from"})if(n.opt(key) instanceof String)safe.put(key,n.getString(key));
            String key=safe.toString();if(notices.stream().anyMatch(old->old.toString().equals(key)))return;
            notices.addFirst(safe);while(notices.size()>4)notices.removeLast();
    }
    private void disconnected(){
        connected=false;
        try{long now=System.currentTimeMillis(),arrived=elapsed.getAsLong();
            emit(voice.connection(false,now,arrived));if(mascotEnabled)emit(MascotEvents.reset(now,arrived));
        }catch(Exception ignored){ }
    }
    private void run(){while(!closed){HttpURLConnection c=null;
        try{c=(HttpURLConnection)new URL(base+"/api/events").openConnection();connection=c;
            c.setConnectTimeout(3000);c.setReadTimeout(30000);c.setInstanceFollowRedirects(false);c.setRequestProperty("Accept","text/event-stream");
            if(closed)return;if(c.getResponseCode()!=200||!String.valueOf(c.getContentType()).startsWith("text/event-stream"))throw new java.io.IOException("Feed unavailable");
            connected=true;
            // Satellite availability comes from its snapshot/live event, not HTTP status.
            try(InputStream in=c.getInputStream()){SseFrames.read(in,()->closed,this::accept);}
        }catch(Exception ignored){/* Reconnect below, independently of measurements and photos. */}
        finally{disconnected();connection=null;if(c!=null)c.disconnect();}
        if(!closed)try{Thread.sleep(5000);}catch(InterruptedException e){if(closed)return;}
    }}
    synchronized void close(){if(closed)return;closed=true;connected=false;worker.interrupt();HttpURLConnection c=connection;
        if(c!=null){Thread closer=new Thread(c::disconnect,"moli-tv-events-close");closer.setDaemon(true);closer.start();}}
}
