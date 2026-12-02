package org.moli.tv;

import android.app.Activity;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import java.io.File;

/** Explicit DUMP-protected shell entry point. Public-key provisioning only, with no UI or network. */
public final class PhotoKeyProvisionReceiver extends BroadcastReceiver {
    private static final String ACTION = "org.moli.tv.PROVISION_PHOTO_KEY";
    @Override public void onReceive(Context context, Intent intent) {
        if (intent == null || !ACTION.equals(intent.getAction())) {
            setResultCode(Activity.RESULT_CANCELED);
            setResultData("unsupported");
            return;
        }
        File root = context.getApplicationContext().getFilesDir();
        PendingResult result = goAsync();
        new Thread(() -> {
            try {
                PhotoSync.provisionDeviceKey(root);
                result.setResultCode(Activity.RESULT_OK);
                result.setResultData("ready");
            } catch (Exception unavailable) {
                // Never return exception details or key material through broadcast results/logs.
                result.setResultCode(Activity.RESULT_CANCELED);
                result.setResultData("unavailable");
            } finally { result.finish(); }
        }, "moli-photo-key-provision").start();
    }
}
