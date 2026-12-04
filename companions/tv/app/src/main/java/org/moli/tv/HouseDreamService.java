package org.moli.tv;
import android.service.dreams.DreamService;
/** Screensaver selected through Android's dream settings. */
public final class HouseDreamService extends DreamService {
    private TvWebView display;
    @Override public void onAttachedToWindow(){super.onAttachedToWindow();setInteractive(false);setFullscreen(true);setScreenBright(false);
        try{display=new TvWebView(this,()->{display=null;finish();});setContentView(display);}catch(Exception e){finish();}
    }
    private void releaseDisplay(){if(display!=null){display.release();display=null;}}
    @Override public void onDreamingStopped(){releaseDisplay();super.onDreamingStopped();}
    @Override public void onDetachedFromWindow(){releaseDisplay();super.onDetachedFromWindow();}
}
