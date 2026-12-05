package expo.modules.molialert

import android.app.Activity
import android.app.KeyguardManager
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.TypedValue
import android.view.Gravity
import android.view.WindowManager
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView

/**
 * What an alert opens. Phone unlocked: Moli straight away (its page shows
 * the alarm popup). Locked: what happened, over the lock screen, and « Open
 * Moli », which asks to unlock first; Moli itself never shows over the lock
 * screen (its tiles open the gate). Gone by itself after a minute.
 */
class AlertActivity : Activity() {
  private val handler = Handler(Looper.getMainLooper())
  private val done = Runnable { finish() }

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
      setShowWhenLocked(true)
      setTurnScreenOn(true)
    } else {
      @Suppress("DEPRECATION")
      window.addFlags(WindowManager.LayoutParams.FLAG_SHOW_WHEN_LOCKED or WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON)
    }
    window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
    show(intent)
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    show(intent)
  }

  override fun onDestroy() {
    handler.removeCallbacks(done)
    super.onDestroy()
  }

  private fun show(intent: Intent) {
    val keyguard = getSystemService(KeyguardManager::class.java)
    if (keyguard == null || !keyguard.isKeyguardLocked) {
      openMoli()
      return
    }
    setContentView(screen(intent.getStringExtra(Alert.EXTRA_TITLE) ?: "Moli", intent.getStringExtra(Alert.EXTRA_TEXT) ?: ""))
    handler.removeCallbacks(done)
    handler.postDelayed(done, Alert.SHOWN_MS)
  }

  private fun unlockThenOpen() {
    val keyguard = getSystemService(KeyguardManager::class.java)
    if (keyguard == null || !keyguard.isKeyguardLocked) {
      openMoli()
      return
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      keyguard.requestDismissKeyguard(
        this,
        object : KeyguardManager.KeyguardDismissCallback() {
          override fun onDismissSucceeded() = openMoli()
        },
      )
    } else {
      @Suppress("DEPRECATION")
      window.addFlags(WindowManager.LayoutParams.FLAG_DISMISS_KEYGUARD)
      openMoli()
    }
  }

  private fun openMoli() {
    Alert.cancel(this)
    packageManager.getLaunchIntentForPackage(packageName)?.let {
      it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED)
      startActivity(it)
    }
    finish()
  }

  private fun dismiss() {
    Alert.cancel(this)
    finish()
  }

  private fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics).toInt()

  /** Moli's colours (app.json): dark ground, warm yellow. */
  private fun screen(title: String, text: String) =
    LinearLayout(this).apply {
      orientation = LinearLayout.VERTICAL
      gravity = Gravity.CENTER
      setBackgroundColor(Color.parseColor("#161512"))
      setPadding(dp(28f), dp(48f), dp(28f), dp(48f))
      addView(TextView(context).apply {
        this.text = title
        setTextColor(Color.parseColor("#E8B931"))
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 30f)
        typeface = Typeface.DEFAULT_BOLD
        gravity = Gravity.CENTER
      })
      addView(TextView(context).apply {
        this.text = text
        setTextColor(Color.parseColor("#F2EEE6"))
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
        gravity = Gravity.CENTER
        setPadding(0, dp(16f), 0, dp(40f))
      })
      addView(button(getString(R.string.moli_alert_open), "#E8B931", "#1D1A15") { unlockThenOpen() })
      addView(button(getString(R.string.moli_alert_dismiss), "#2A2823", "#F2EEE6") { dismiss() })
    }

  private fun button(label: String, ground: String, ink: String, onClick: () -> Unit) =
    Button(this).apply {
      text = label
      isAllCaps = false
      setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
      setTextColor(Color.parseColor(ink))
      background = GradientDrawable().apply {
        cornerRadius = dp(28f).toFloat()
        setColor(Color.parseColor(ground))
      }
      layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(56f)).apply {
        topMargin = dp(12f)
      }
      setOnClickListener { onClick() }
    }
}
