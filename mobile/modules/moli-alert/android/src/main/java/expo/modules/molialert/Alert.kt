package expo.modules.molialert

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.media.AudioAttributes
import android.media.RingtoneManager
import android.os.Build
import org.json.JSONObject

/**
 * An alert from the house (`moli: alert` in the push, crates/moli-phones):
 * a notification that opens [AlertActivity] full screen, like an incoming
 * call. Android does so only when the phone is locked or asleep; in use, it
 * shows a banner on top instead, which opens Moli when touched.
 */
object Alert {
  const val CHANNEL = "moli_alert"
  const val NOTIFICATION_ID = 7461
  const val EXTRA_TITLE = "moli_alert_title"
  const val EXTRA_TEXT = "moli_alert_text"
  /** As long as the alarm popup in Moli shows. */
  const val SHOWN_MS = 60_000L

  private const val PREFS = "moli_alert"
  private const val ASKED = "asked"

  /** Expo's push, seen from Firebase: our `data` is the JSON in `body`. */
  fun isAlert(data: Map<String, String>): Boolean =
    try {
      data["body"]?.let { JSONObject(it).optString("moli") } == "alert"
    } catch (_: Exception) {
      false
    }

  fun show(context: Context, title: String, text: String) {
    val manager = context.getSystemService(NotificationManager::class.java) ?: return
    channel(context, manager)
    val open = Intent(context, AlertActivity::class.java)
      .putExtra(EXTRA_TITLE, title)
      .putExtra(EXTRA_TEXT, text)
      .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
    val pending = PendingIntent.getActivity(
      context,
      0,
      open,
      PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )
    val builder =
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
        Notification.Builder(context, CHANNEL).setTimeoutAfter(SHOWN_MS)
      } else {
        @Suppress("DEPRECATION")
        Notification.Builder(context)
          .setPriority(Notification.PRIORITY_MAX)
          .setDefaults(Notification.DEFAULT_ALL)
      }
    val notification = builder
      .setSmallIcon(icon(context))
      .setColor(0xFFE8B931.toInt())
      .setContentTitle(title)
      .setContentText(text)
      .setStyle(Notification.BigTextStyle().bigText(text))
      .setCategory(Notification.CATEGORY_ALARM)
      .setVisibility(Notification.VISIBILITY_PUBLIC)
      .setAutoCancel(true)
      .setContentIntent(pending)
      .setFullScreenIntent(pending, true)
      .build()
    try {
      manager.notify(NOTIFICATION_ID, notification)
    } catch (_: SecurityException) {
      // Notifications not allowed: nothing can be shown.
    }
  }

  fun cancel(context: Context) {
    context.getSystemService(NotificationManager::class.java)?.cancel(NOTIFICATION_ID)
  }

  /** Loud, on top, heard even on a phone set to silent (the alarm's sound). */
  private fun channel(context: Context, manager: NotificationManager) {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
    if (manager.getNotificationChannel(CHANNEL) != null) return
    val channel = NotificationChannel(
      CHANNEL,
      context.getString(R.string.moli_alert_channel),
      NotificationManager.IMPORTANCE_HIGH,
    ).apply {
      description = context.getString(R.string.moli_alert_channel_about)
      enableVibration(true)
      vibrationPattern = longArrayOf(0, 600, 300, 600, 300, 600)
      lockscreenVisibility = Notification.VISIBILITY_PUBLIC
      setSound(
        RingtoneManager.getDefaultUri(RingtoneManager.TYPE_NOTIFICATION),
        AudioAttributes.Builder()
          .setUsage(AudioAttributes.USAGE_ALARM)
          .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
          .build(),
      )
    }
    manager.createNotificationChannel(channel)
  }

  /** expo-notifications' icon (app.json), else the app's own. */
  private fun icon(context: Context): Int {
    val id = context.resources.getIdentifier("notification_icon", "drawable", context.packageName)
    return if (id != 0) id else context.applicationInfo.icon
  }

  /** Android 14+ lets only calls and alarm clocks open full screen unless
   *  the person allows it (Settings → Apps → Moli → full screen). */
  fun allowed(context: Context): Boolean {
    if (Build.VERSION.SDK_INT < 34) return true
    return context.getSystemService(NotificationManager::class.java)?.canUseFullScreenIntent() ?: false
  }

  fun shouldAsk(context: Context): Boolean =
    !allowed(context) && !context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(ASKED, false)

  fun asked(context: Context) {
    context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(ASKED, true).apply()
  }
}
