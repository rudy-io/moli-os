package org.moli.auto

import android.app.Activity
import android.content.ComponentName
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.media.MediaMetadata
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.wifi.WifiManager
import android.bluetooth.BluetoothManager
import android.service.notification.NotificationListenerService
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream

/** Only media sessions are read. Notifications are neither stored nor sent to Moli. */
class MusicAccess : NotificationListenerService()

class DevicePanel(private val activity: Activity, private val musicPackage: () -> String) {
    private val pm get() = activity.packageManager
    private fun bitmap(b: Bitmap): String {
        val out = ByteArrayOutputStream()
        b.compress(Bitmap.CompressFormat.PNG, 100, out)
        return "data:image/png;base64," + Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
    }
    fun apps(): String {
        val intent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        val rows = pm.queryIntentActivities(intent, 0).filter { it.activityInfo.packageName != activity.packageName }
            .distinctBy { it.activityInfo.packageName }.sortedBy { it.loadLabel(pm).toString().lowercase() }
        return JSONArray().apply { rows.forEach { r ->
            val icon = Bitmap.createBitmap(96, 96, Bitmap.Config.ARGB_8888)
            r.loadIcon(pm).apply { setBounds(0, 0, 96, 96); draw(Canvas(icon)) }
            put(JSONObject().put("package", r.activityInfo.packageName).put("name", r.loadLabel(pm).toString()).put("icon", bitmap(icon)))
        } }.toString()
    }
    fun launch(pkg: String): Boolean {
        if (pkg == activity.packageName) return false
        val intent = pm.getLaunchIntentForPackage(pkg) ?: return false
        activity.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        return true
    }
    private fun musicController() = (activity.getSystemService(Activity.MEDIA_SESSION_SERVICE) as MediaSessionManager)
        .getActiveSessions(ComponentName(activity, MusicAccess::class.java))
        .sortedByDescending { it.playbackState?.state == PlaybackState.STATE_PLAYING }
        .let { sessions -> sessions.firstOrNull { it.packageName == musicPackage() } ?: sessions.firstOrNull() }

    fun media(): JSONObject = try {
        val c = musicController()
        val d = c?.metadata
        JSONObject().put("allowed", true).put("active", c != null)
            .put("title", d?.getString(MediaMetadata.METADATA_KEY_TITLE) ?: "")
            .put("artist", d?.getString(MediaMetadata.METADATA_KEY_ARTIST) ?: "")
            .put("playing", c?.playbackState?.state == PlaybackState.STATE_PLAYING)
            .apply {
                val art = d?.getBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART) ?: d?.getBitmap(MediaMetadata.METADATA_KEY_ART)
                if (art != null) put("art", bitmap(Bitmap.createScaledBitmap(art, 192, 192, true)))
            }
    } catch (_: SecurityException) { JSONObject().put("allowed", false).put("active", false) }

    fun transport(action: String) {
        runCatching {
            val c = musicController() ?: return
            when (action) {
                "previous" -> c.transportControls.skipToPrevious()
                "next" -> c.transportControls.skipToNext()
                "toggle" -> if (c.playbackState?.state == PlaybackState.STATE_PLAYING) c.transportControls.pause() else c.transportControls.play()
            }
        }
    }
    fun network(): JSONObject {
        val cm = activity.getSystemService(Activity.CONNECTIVITY_SERVICE) as ConnectivityManager
        val caps = cm.allNetworks.mapNotNull { cm.getNetworkCapabilities(it) }
        val wifi = caps.any { it.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) }
        val vpn = caps.any { it.hasTransport(NetworkCapabilities.TRANSPORT_VPN) }
        val ssid = runCatching { (activity.applicationContext.getSystemService(Activity.WIFI_SERVICE) as WifiManager).connectionInfo.ssid.trim('"') }.getOrNull()
        val bt = runCatching { (activity.getSystemService(Activity.BLUETOOTH_SERVICE) as BluetoothManager).adapter?.isEnabled }.getOrNull()
        val saved = activity.getPreferences(0).getString("phoneWifi", null)
        return JSONObject().put("wifi", wifi).put("ssid", if (wifi && ssid != "<unknown ssid>") ssid ?: "" else "")
            .put("phone", wifi && saved != null && saved == ssid).put("bluetooth", bt ?: JSONObject.NULL)
            .put("vpn", vpn)
    }
    fun rememberPhoneWifi() {
        val ssid = network().optString("ssid")
        if (ssid.isNotBlank()) activity.getPreferences(0).edit().putString("phoneWifi", ssid).apply()
    }
}