package org.moli.tv;
import android.app.Activity;
import android.os.Bundle;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.widget.TextView;

/** Explicit ADB preview, never opens on boot or when a video plays. */
public final class TvPreviewActivity extends Activity {
    private TvWebView display;
    @Override public void onCreate(Bundle state){super.onCreate(state);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        try{display=new TvWebView(this,()->{display=null;finish();},getIntent().getBooleanExtra("demo",false));setContentView(display);}catch(Exception e){getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);TextView text=new TextView(this);text.setText(R.string.invalid_config);setContentView(text);}
        getWindow().getDecorView().post(()->{if(getWindow().getInsetsController()!=null)getWindow().getInsetsController().hide(WindowInsets.Type.systemBars());});
    }
    @Override public void onPause(){super.onPause();if(display!=null){display.release();display=null;}finish();}
}
