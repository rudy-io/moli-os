package org.moli.auto

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.content.pm.PackageManager
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings as AndroidSettings
import android.speech.RecognizerIntent
import android.text.InputType
import android.util.AtomicFile
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.webkit.WebViewAssetLoader
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

class MainActivity : Activity(), LocationListener {
    override fun attachBaseContext(base: android.content.Context) {
        val configuration = android.content.res.Configuration(base.resources.configuration)
        configuration.setLocale(java.util.Locale.forLanguageTag(Settings(base).language()))
        super.attachBaseContext(base.createConfigurationContext(configuration))
    }
    private lateinit var web: WebView
    private lateinit var settings: Settings
    private lateinit var panel: DevicePanel
    private lateinit var toys: ToyAudio
    private lateinit var copilot: Copilot
    private val handler = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor()
    private val polling = AtomicBoolean(false)
    private val actionBusy = AtomicBoolean(false)
    private val generation = AtomicLong(0)
    @Volatile private var actions = emptyMap<String, String>()
    @Volatile private var received = 0L
    @Volatile private var currentSpeed: Double? = null
    @Volatile private var speedAt = 0L
    @Volatile private var gpsAt = 0L
    @Volatile private var copilotMeasurements = "{}"
    @Volatile private var active = false
    private var loaded = false
    private val ticker = object : Runnable {
        override fun run() { if (!active) return; poll(); js("device", panel.media(), panel.network()); handler.postDelayed(this, 5_000) }
    }
    private val locations by lazy { getSystemService(LOCATION_SERVICE) as LocationManager }
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        settings = Settings(this); panel = DevicePanel(this) { settings.config().optJSONObject("apps")?.optString("music") ?: "" }
        toys = ToyAudio(this); copilot = Copilot(this, settings) { answer -> runOnUiThread { if (active) js("answer", answer) } }
        window.addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        web = WebView(this)
        WebView.setWebContentsDebuggingEnabled(BuildConfig.DEBUG)
        web.settings.apply { javaScriptEnabled = true; domStorageEnabled = false; allowFileAccess = false; allowContentAccess = false; mediaPlaybackRequiresUserGesture = true; cacheMode = android.webkit.WebSettings.LOAD_NO_CACHE; mixedContentMode = android.webkit.WebSettings.MIXED_CONTENT_NEVER_ALLOW; textZoom = 100 }
        val loader = WebViewAssetLoader.Builder().addPathHandler("/assets/", WebViewAssetLoader.AssetsPathHandler(this))
            .addPathHandler("/model/") { path ->
                if (path == "vehicle.glb" && getFileStreamPath("vehicle.glb").exists()) WebResourceResponse("model/gltf-binary", null, openFileInput("vehicle.glb")) else blocked()
            }.build()
        web.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true
            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse = loader.shouldInterceptRequest(request.url) ?: blocked()
        }
        web.addJavascriptInterface(Bridge(), "MoliNative")
        setContentView(web)
        web.loadUrl("https://appassets.androidplatform.net/assets/index.html")
        // Optional waking of user-selected apps happens only when this app is manually opened.
        val wake = settings.config().optJSONArray("wakeApps") ?: JSONArray()
        for (i in 0 until minOf(wake.length(), 8)) runCatching { panel.launch(wake.optString(i)) }
    }
    private fun blocked() = WebResourceResponse("text/plain", "UTF-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(byteArrayOf()))
    private fun js(method: String, vararg args: Any) {
        if (!loaded || isDestroyed) return
        val encoded = args.joinToString(",") { if (it is JSONObject || it is JSONArray || it is Number || it is Boolean) it.toString() else JSONObject.quote(it.toString()) }
        web.evaluateJavascript("window.MoliAuto && window.MoliAuto.$method($encoded)", null)
    }
    private fun configure() { js("configure", settings.safeConfig(), runCatching { JSONObject(getPreferences(0).getString("ui", "{}")!!) }.getOrDefault(JSONObject())) }
    private fun result(key: String) = runOnUiThread { if (active) js("result", key) }
    private fun poll() {
        if (!loaded || !polling.compareAndSet(false, true)) return
        val c = settings.config(); val token = settings.token(); val epoch = generation.get()
        if (!Policy.endpoint(c.optString("moli")) || token.isEmpty()) { polling.set(false); return }
        worker.execute {
            try {
                val (status, body) = Http.request(c.getString("moli").trimEnd('/') + "/api/car/$token/dashboard")
                require(status == 200)
                val data = JSONObject(body)
                val allowed = data.optJSONArray("actions") ?: JSONArray()
                val validated = mutableMapOf<String, String>()
                for (i in 0 until minOf(allowed.length(), 40)) { val a = allowed.optJSONObject(i) ?: continue; val id = a.optString("id"); if (Policy.actionId(id)) validated[id] = a.optString("name").take(100) }
                runOnUiThread {
                    if (epoch == generation.get() && active) {
                        actions = validated; received = SystemClock.elapsedRealtime()
                        val car = data.optJSONObject("car"); val points = car?.optJSONObject("points") ?: car
                        val values = mutableMapOf<String, Double>()
                        for (key in Policy.telemetryFields) { val value = points?.opt(key); if (value is Number) values[key] = value.toDouble() }
                        val safeMeasurements = Policy.measurements(values).toMutableMap()
                        val speedMeta = data.optJSONObject("car_meta")?.optJSONObject("speed")
                        if (Policy.serverSpeed(values["speed"], speedMeta?.optLong("ts", 0) ?: 0, speedMeta?.optBoolean("online") == true, System.currentTimeMillis()) == null) safeMeasurements.remove("speed")
                        copilotMeasurements = JSONObject(safeMeasurements as Map<*, *>).toString()
                        if (received - gpsAt >= 4_000) {
                            val meta = data.optJSONObject("car_meta")?.optJSONObject("speed")
                            val sourceAt = meta?.optLong("ts", 0) ?: 0
                            val wallNow = System.currentTimeMillis()
                            currentSpeed = Policy.serverSpeed(values["speed"], sourceAt, meta?.optBoolean("online") == true, wallNow)
                            speedAt = if (currentSpeed == null) 0 else received - (wallNow - sourceAt)
                        }
                        js("dashboard", data)
                    }
                }
            } catch (_: Exception) { /* Staleness, not fabricated zero values, is shown by the UI. */ }
            finally { polling.set(false) }
        }
    }
    private fun requestAction(id: String) {
        val now = SystemClock.elapsedRealtime()
        val label = actions[id]
        if (!Policy.actionId(id) || label == null || !Policy.fresh(received, now) || actionBusy.get()) { result("stale"); return }
        val epoch = generation.get()
        AlertDialog.Builder(this).setTitle(R.string.confirm_action).setMessage(label).setNegativeButton(R.string.cancel, null).setPositiveButton(R.string.execute) { _, _ ->
            if (epoch != generation.get() || !Policy.fresh(received, SystemClock.elapsedRealtime()) || !actions.containsKey(id) || !actionBusy.compareAndSet(false, true)) { result("stale"); return@setPositiveButton }
            val c = settings.config(); val token = settings.token()
            val pending = PendingAction(id, epoch, SystemClock.elapsedRealtime())
            worker.execute {
                try {
                    val sent = pending.dispatch(generation.get(), active, actions.keys, received, SystemClock.elapsedRealtime()) {
                        require(Policy.endpoint(c.optString("moli")) && token.isNotEmpty())
                        val (status, body) = Http.request(c.getString("moli").trimEnd('/') + "/api/car/$token/action/$id", "{}")
                        if (epoch == generation.get()) result(Policy.result(status, runCatching { JSONObject(body).optBoolean("ok") }.getOrDefault(false)))
                    }
                    if (!sent) result("stale")
                }
                catch (_: Exception) { result("error") } finally { actionBusy.set(false) }
            }
        }.show()
    }
    private fun parked(): Boolean {
        val now = SystemClock.elapsedRealtime()
        val limit = if (speedAt == gpsAt) 4_000 else 20_000
        return currentSpeed?.let { it < 2 && speedAt > 0 && now >= speedAt && now - speedAt < limit } == true
    }
    private fun startGps() {
        if (checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) != PackageManager.PERMISSION_GRANTED) return
        runCatching { locations.requestLocationUpdates(LocationManager.GPS_PROVIDER, 500L, 0f, this) }
    }
    override fun onLocationChanged(location: Location) {
        if (!location.hasSpeed() || !location.hasAccuracy() || location.accuracy > 50 || SystemClock.elapsedRealtimeNanos() - location.elapsedRealtimeNanos > 4_000_000_000L) return
        val value = (location.speed * 3.6).coerceAtLeast(0.0)
        currentSpeed = value; speedAt = SystemClock.elapsedRealtime(); gpsAt = speedAt; js("gps", value)
        if (value >= 2) toys.stop()
    }
    override fun onResume() { super.onResume(); active = true; handler.removeCallbacks(ticker); handler.post(ticker); startGps() }
    override fun onPause() { active = false; generation.incrementAndGet(); handler.removeCallbacks(ticker); locations.removeUpdates(this); toys.stop(); copilot.stop(); super.onPause() }
    override fun onDestroy() { handler.removeCallbacksAndMessages(null); worker.shutdownNow(); toys.stop(); copilot.close(); web.removeJavascriptInterface("MoliNative"); web.destroy(); super.onDestroy() }
    @Deprecated("Legacy API supports Android 10 head units")
    override fun onBackPressed() { web.evaluateJavascript("window.MoliAuto && window.MoliAuto.back()") { if (it != "true") finish() } }
    private fun system(action: String) { runCatching { startActivity(Intent(action)) }.onFailure { result("error") } }
    private fun editSettings() {
        val layout = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(30, 20, 30, 20) }
        layout.addView(TextView(this).apply { setText(R.string.settings_help) })
        val config = EditText(this).apply { hint = getString(R.string.config_hint); inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE; minLines = 5; maxLines = 12; setText(settings.config().let { if (it.length() == 0) defaultConfig() else it }.toString(2)) }
        val token = EditText(this).apply { hint = getString(R.string.token_hint); inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD; importantForAutofill = android.view.View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS }
        layout.addView(config); layout.addView(token)
        val dialog = AlertDialog.Builder(this).setTitle(R.string.settings).setView(ScrollView(this).apply { addView(layout) }).setNegativeButton(R.string.cancel, null).setPositiveButton(R.string.save, null).create()
        dialog.setOnShowListener { dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
            try {
                // Validate first; never preserve credentials when switching server origins.
                val next = JSONObject(config.text.toString()); val old = settings.config().optString("moli"); val oldLanguage = settings.language()
                val entered = token.text.toString().trim()
                require(entered.isBlank() || entered == "-" || Regex("[A-Za-z0-9_-]{16,256}").matches(entered))
                settings.saveConfig(next.toString())
                if (old != next.optString("moli")) settings.setToken("-")
                settings.setToken(entered)
                generation.incrementAndGet(); actions = emptyMap(); received = 0; currentSpeed = null; speedAt = 0; gpsAt = 0; copilotMeasurements = "{}"
                js("reset"); configure(); poll(); dialog.dismiss()
                if (oldLanguage != settings.language()) recreate()
            } catch (_: Exception) { Toast.makeText(this, R.string.invalid, Toast.LENGTH_LONG).show() }
        } }; dialog.show()
    }
    private fun defaultConfig() = JSONObject("""{"moli":"","language":"fr","vehicleName":"","shared":[],"apps":{"navigation":"com.waze","music":"com.google.android.apps.youtube.music","phone":"","radio":"","diagnostics":"","vpn":""},"copilot":{"enabled":false,"url":"http://127.0.0.1:11434","model":""},"wakeApps":[],"homeRedirect":{"enabled":false,"package":"","activity":""}}""")
    inner class Bridge {
        @JavascriptInterface fun ready() = runOnUiThread { loaded = true; configure(); poll() }
        @JavascriptInterface fun settings() = runOnUiThread { editSettings() }
        @JavascriptInterface fun savePreferences(value: String) { if (value.length < 40_000) runCatching { JSONObject(value); getPreferences(0).edit().putString("ui", value).apply() } }
        @JavascriptInterface fun apps(): String = runCatching { panel.apps() }.getOrDefault("[]")
        @JavascriptInterface fun openApp(pkg: String) = runOnUiThread { if (!Policy.packageName(pkg) || !runCatching { panel.launch(pkg) }.getOrDefault(false)) result("appMissing") }
        @JavascriptInterface fun launch(alias: String) = runOnUiThread { if (alias in setOf("navigation", "music", "phone", "radio", "diagnostics", "vpn")) openApp(settings.config().optJSONObject("apps")?.optString(alias) ?: "") }
        @JavascriptInterface fun mediaControl(action: String) = runOnUiThread { panel.transport(action); js("device", panel.media(), panel.network()) }
        @JavascriptInterface fun musicPermission() = runOnUiThread { system(AndroidSettings.ACTION_NOTIFICATION_LISTENER_SETTINGS) }
        @JavascriptInterface fun systemSettings() = runOnUiThread { system(AndroidSettings.ACTION_SETTINGS) }
        @JavascriptInterface fun homeChoice() = runOnUiThread { system(AndroidSettings.ACTION_HOME_SETTINGS) }
        @JavascriptInterface fun homeRedirectSettings() = runOnUiThread { system(AndroidSettings.ACTION_ACCESSIBILITY_SETTINGS) }
        @JavascriptInterface fun phoneWifi() = runOnUiThread { panel.rememberPhoneWifi(); js("device", panel.media(), panel.network()) }
        @JavascriptInterface fun locationPermission() = runOnUiThread { requestPermissions(arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION), 10) }
        @JavascriptInterface fun bluetoothPermission() = runOnUiThread { if (android.os.Build.VERSION.SDK_INT >= 31) requestPermissions(arrayOf(Manifest.permission.BLUETOOTH_CONNECT), 13) }
        @JavascriptInterface fun action(id: String) = runOnUiThread { requestAction(id) }
        @JavascriptInterface fun ask(question: String) { if (parked()) copilot.ask(question, if (Policy.fresh(received, SystemClock.elapsedRealtime())) copilotMeasurements else "{}") else result("parkOnly") }
        @JavascriptInterface fun speak(text: String) = runOnUiThread { copilot.speak(text) }
        @JavascriptInterface fun stopVoice() = runOnUiThread { copilot.stop() }
        @JavascriptInterface fun listen() = runOnUiThread { if (!parked()) { result("parkOnly"); return@runOnUiThread }; runCatching { startActivityForResult(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM).putExtra(RecognizerIntent.EXTRA_LANGUAGE, settings.language()).putExtra(RecognizerIntent.EXTRA_PROMPT, getString(R.string.recognize)), 11) }.onFailure { result("error") } }
        @JavascriptInterface fun playToy(name: String) = runOnUiThread { if (parked()) toys.play(name) else result("parkOnly") }
        @JavascriptInterface fun stopToy() = runOnUiThread { toys.stop() }
        @JavascriptInterface fun chooseModel() = runOnUiThread { startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*"), 12) }
        @JavascriptInterface fun defaultModel() = runOnUiThread { deleteFile("vehicle.glb"); configure() }
    }
    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, results: IntArray) { super.onRequestPermissionsResult(requestCode, permissions, results); if (requestCode == 10 && active) startGps() }
    @Deprecated("Legacy API supports Android 10 head units")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (resultCode != RESULT_OK) return
        if (requestCode == 11) data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()?.let { js("dictation", it.take(1200)) }
        if (requestCode == 12) data?.data?.let { importModel(it) }
    }
    private fun importModel(uri: Uri) {
        worker.execute {
            try {
                val bytes = contentResolver.openInputStream(uri)!!.use { input -> val out = ByteArrayOutputStream(); val buf = ByteArray(8192); while (true) { val n = input.read(buf); if (n < 0) break; require(out.size() + n <= 12 * 1024 * 1024); out.write(buf, 0, n) }; out.toByteArray() }
                require(bytes.size >= 20)
                val header = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
                require(header.int == 0x46546C67 && header.int == 2 && header.int == bytes.size)
                val length = header.int; require(header.int == 0x4E4F534A && length > 0 && length <= bytes.size - 20)
                val json = JSONObject(String(bytes, 20, length, Charsets.UTF_8))
                for (key in listOf("buffers", "images")) { val items = json.optJSONArray(key) ?: continue; for (i in 0 until items.length()) { val resource = items.getJSONObject(i).optString("uri"); require(resource.isEmpty() || resource.startsWith("data:")) } }
                // Compressed/extension content is not fetched or executed by this viewer.
                require(json.optJSONArray("extensionsRequired")?.length() ?: 0 == 0)
                val file = AtomicFile(getFileStreamPath("vehicle.glb")); val output = file.startWrite()
                try { output.write(bytes); file.finishWrite(output) } catch (e: Exception) { file.failWrite(output); throw e }
                runOnUiThread { Toast.makeText(this, R.string.model_saved, Toast.LENGTH_SHORT).show(); configure() }
            } catch (_: Exception) { runOnUiThread { Toast.makeText(this, R.string.model_error, Toast.LENGTH_LONG).show() } }
        }
    }
}
