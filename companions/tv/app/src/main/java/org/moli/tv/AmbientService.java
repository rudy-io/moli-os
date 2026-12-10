package org.moli.tv;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.graphics.PixelFormat;
import android.hardware.display.DisplayManager;
import android.hardware.input.InputManager;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.provider.Settings;
import android.util.Log;
import android.view.Gravity;
import android.view.Display;
import android.view.WindowManager;
import java.io.FileDescriptor;
import java.io.PrintWriter;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

public final class AmbientService extends Service {
    private static final String TAG = "MoliAmbient", CHANNEL = "photos";
    private final AmbientState state = new AmbientState();
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private Config config;
    private MoliClient client;
    private WindowManager windows;
    private AmbientView overlay;
    private Future<?> inFlight;
    private long successfulReads, failedReads;
    private boolean receiverRegistered, destroyed, windowAdded;

    private final BroadcastReceiver dreams = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            String action = intent.getAction();
            if (Intent.ACTION_DREAMING_STARTED.equals(action)) beginDream();
            else if (Intent.ACTION_DREAMING_STOPPED.equals(action) || Intent.ACTION_SCREEN_OFF.equals(action)) endDream();
        }
    };
    private final Runnable refresh = new Runnable() {
        @Override public void run() {
            if (!state.isDreaming()) return;
            if (inFlight == null || inFlight.isDone()) {
                long generation = state.generation();
                inFlight = worker.submit(() -> {
                    try {
                        MoliClient.Sample sample = client.read();
                        main.post(() -> {
                            if (!destroyed && state.accepts(generation) && overlay != null) {
                                successfulReads++; overlay.update(sample);
                            }
                        });
                    } catch (Exception failure) {
                        main.post(() -> { if (!destroyed && state.accepts(generation)) failedReads++; });
                        // Never log a URL, response body or credentials.
                        Log.w(TAG, "Read unavailable: " + failure.getClass().getSimpleName());
                    }
                });
            }
            main.postDelayed(this, 15_000);
        }
    };
    private final Runnable repaint = new Runnable() {
        @Override public void run() {
            if (!state.isDreaming()) return;
            if (overlay != null) overlay.invalidate();
            main.postDelayed(this, 5_000);
        }
    };

    @Override public void onCreate() {
        super.onCreate();
        NotificationManager notifications = getSystemService(NotificationManager.class);
        NotificationChannel channel = new NotificationChannel(CHANNEL, getString(R.string.channel_name), NotificationManager.IMPORTANCE_MIN);
        channel.setSound(null, null); channel.enableVibration(false); channel.setShowBadge(false);
        notifications.createNotificationChannel(channel);
        Notification notification = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.ic_house).setContentTitle(getString(R.string.app_name))
                .setContentText(getString(R.string.notification_text)).setOngoing(true)
                .setOnlyAlertOnce(true).setShowWhen(false).setCategory(Notification.CATEGORY_SERVICE).build();
        startForeground(1, notification);
        windows = getSystemService(WindowManager.class);
        try { config = Config.load(this); client = new MoliClient(config); }
        catch (Exception failure) { Log.e(TAG, "Invalid configuration: " + failure.getClass().getSimpleName()); stopSelf(); return; }
        IntentFilter filter = new IntentFilter();
        filter.addAction(Intent.ACTION_DREAMING_STARTED); filter.addAction(Intent.ACTION_DREAMING_STOPPED);
        filter.addAction(Intent.ACTION_SCREEN_OFF);
        registerReceiver(dreams, filter, Context.RECEIVER_EXPORTED);
        receiverRegistered = true;
        Log.i(TAG, "Ready, invisible until the next Google screensaver start");
    }
    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent == null ? null : intent.getAction();
        if ("org.moli.tv.ACTIVATE".equals(action) || "org.moli.tv.DEACTIVATE".equals(action)) {
            boolean enabled = "org.moli.tv.ACTIVATE".equals(action);
            getPackageManager().setComponentEnabledSetting(new ComponentName(this, BootReceiver.class),
                    enabled ? PackageManager.COMPONENT_ENABLED_STATE_ENABLED : PackageManager.COMPONENT_ENABLED_STATE_DISABLED,
                    PackageManager.DONT_KILL_APP);
            Log.i(TAG, "Startup enabled=" + enabled);
            if (!enabled) { stopSelf(); return START_NOT_STICKY; }
        }
        return START_STICKY;
    }
    @Override public IBinder onBind(Intent intent) { return null; }

    private boolean expectedDream() {
        String value = Settings.Secure.getString(getContentResolver(), "screensaver_components");
        if (value == null || config == null) return false;
        // This prototype only accepts a single configured dream, never an ambiguous list.
        String[] components = value.split(",");
        if (components.length != 1) return false;
        ComponentName name = ComponentName.unflattenFromString(components[0]);
        Display display = getSystemService(DisplayManager.class).getDisplay(Display.DEFAULT_DISPLAY);
        return name != null && name.getPackageName().equals(config.dreamPackage)
                && display != null && display.getState() == Display.STATE_ON;
    }
    private void beginDream() {
        if (config == null || state.isDreaming() || !expectedDream() || !Settings.canDrawOverlays(this)) return;
        state.start(true);
        overlay = new AmbientView(this, config);
        float density = getResources().getDisplayMetrics().density;
        int screenWidth = windows.getCurrentWindowMetrics().getBounds().width();
        WindowManager.LayoutParams params = new WindowManager.LayoutParams(
                Math.round(screenWidth * .74f), Math.round(108 * density),
                WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE,
                PixelFormat.TRANSLUCENT);
        params.gravity = Gravity.BOTTOM | Gravity.START;
        if (Build.VERSION.SDK_INT >= 31) {
            params.alpha = Math.min(.8f, getSystemService(InputManager.class).getMaximumObscuringOpacityForTouch());
        }
        params.x = Math.round(28 * density); params.y = Math.round(24 * density);
        params.setTitle("Moli photos only");
        try {
            windows.addView(overlay, params);
            windowAdded = true;
            overlay.setAlpha(0); overlay.animate().alpha(1).setDuration(500).start();
            main.post(refresh); main.post(repaint);
            Log.i(TAG, "Screensaver started: overlay visible");
        } catch (RuntimeException failure) {
            Log.w(TAG, "Overlay unavailable: " + failure.getClass().getSimpleName()); endDream();
        }
    }
    private void endDream() {
        state.stop(); main.removeCallbacks(refresh); main.removeCallbacks(repaint);
        if (inFlight != null) { inFlight.cancel(true); inFlight = null; }
        if (client != null) client.cancel();
        if (overlay != null) {
            overlay.animate().cancel();
            // addView registers before the first frame; isAttachedToWindow can still be false.
            try { if (windowAdded) windows.removeViewImmediate(overlay); }
            finally { windowAdded = false; overlay = null; }
            Log.i(TAG, "Screensaver ended: overlay removed");
        }
    }
    @Override public void onDestroy() {
        destroyed = true; endDream();
        if (receiverRegistered) unregisterReceiver(dreams);
        worker.shutdownNow(); main.removeCallbacksAndMessages(null);
        if (client != null) client.close();
        super.onDestroy();
    }
    @Override protected void dump(FileDescriptor fd, PrintWriter writer, String[] args) {
        writer.println("configured=" + (config != null));
        writer.println("dreaming=" + state.isDreaming());
        writer.println("overlayAttached=" + (overlay != null && overlay.isAttachedToWindow()));
        writer.println("successfulReads=" + successfulReads + " failedReads=" + failedReads);
    }
}
