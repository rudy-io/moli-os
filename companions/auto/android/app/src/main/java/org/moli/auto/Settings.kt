package org.moli.auto

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import org.json.JSONObject
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class Settings(private val context: Context) {
    private val prefs = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
    fun config(): JSONObject = runCatching { JSONObject(prefs.getString("config", "{}")!!) }.getOrDefault(JSONObject())
    fun language() = if (config().optString("language") == "en") "en" else "fr"
    fun saveConfig(value: String) {
        require(value.length <= 30_000)
        val c = JSONObject(value)
        require(!c.has("token"))
        require(c.optString("moli").isBlank() || Policy.endpoint(c.getString("moli")))
        require(c.optString("language", "fr") in listOf("fr", "en"))
        require(c.optString("vehicleName").length <= 60)
        if (c.has("shared")) {
            val shared = c.getJSONArray("shared"); require(shared.length() <= 40)
            for (i in 0 until shared.length()) { val point = shared.getJSONObject(i); require(point.getString("id").length in 1..128 && point.optString("name").length <= 80 && point.optString("unit").length <= 16) }
        }
        if (c.has("apps")) {
            val apps = c.getJSONObject("apps")
            for (key in apps.keys()) { val pkg = apps.getString(key); require(pkg.isEmpty() || Policy.packageName(pkg)) }
        }
        if (c.has("wakeApps")) {
            val apps = c.getJSONArray("wakeApps"); require(apps.length() <= 8)
            for (i in 0 until apps.length()) require(Policy.packageName(apps.getString(i)))
        }
        if (c.has("homeRedirect")) {
            val redirect = c.getJSONObject("homeRedirect")
            require(!redirect.optBoolean("enabled") || Policy.packageName(redirect.optString("package")) && redirect.optString("activity").isNotBlank())
        }
        val copilot = c.optJSONObject("copilot")
        require(copilot?.optBoolean("enabled") != true || Policy.endpoint(copilot.optString("url"), true) && copilot.optString("model").isNotBlank())
        prefs.edit().putString("config", c.toString()).apply()
    }
    fun safeConfig(): JSONObject {
        val c = config()
        return JSONObject().put("language", language()).put("vehicleName", c.optString("vehicleName").take(60))
            .put("shared", c.optJSONArray("shared")).put("modelPresent", context.getFileStreamPath("vehicle.glb").exists())
    }
    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey("vehicle-token", null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
            init(KeyGenParameterSpec.Builder("vehicle-token", KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
        }.generateKey()
    }
    fun setToken(token: String) {
        if (token == "-") { prefs.edit().remove("credential").apply(); return }
        if (token.isBlank()) return
        require(Regex("[A-Za-z0-9_-]{16,256}").matches(token))
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()) }
        val bytes = cipher.iv + cipher.doFinal(token.toByteArray(Charsets.UTF_8))
        prefs.edit().putString("credential", Base64.encodeToString(bytes, Base64.NO_WRAP)).apply()
    }
    fun token(): String = runCatching {
        val bytes = Base64.decode(prefs.getString("credential", ""), Base64.NO_WRAP)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, bytes.copyOfRange(0, 12))) }
        String(cipher.doFinal(bytes.copyOfRange(12, bytes.size)), Charsets.UTF_8)
    }.getOrDefault("")
}
