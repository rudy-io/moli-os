package expo.modules.molible

import android.util.Base64
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

/**
 * Bluetooth relay for Matter pairing. The page (through the app's bridge)
 * asks to connect to the device of a code, to write bytes and to listen; this
 * module tells what the device did (`onBle`). It only moves bytes: Moli runs
 * BTP, PASE and the rest, and keeps the keys and the Thread network.
 */
class MoliBleModule : Module() {
  private val context get() = requireNotNull(appContext.reactContext) { "no context" }
  private var link: Link? = null

  private fun tell(event: Map<String, Any?>) = sendEvent("onBle", event)

  override fun definition() = ModuleDefinition {
    Name("MoliBle")
    Events("onBle")

    Function("available") { Link.available(context) }

    Function("connect") { discriminator: Int, short: Boolean ->
      link?.close()
      link = Link(context, discriminator and 0x0fff, short, ::tell).also { it.start() }
    }

    Function("write") { data: String ->
      val bytes = try { Base64.decode(data, Base64.NO_WRAP) } catch (_: IllegalArgumentException) { null }
      val current = link
      if (bytes == null || current == null) tell(mapOf("type" to "closed", "reason" to "write_failed"))
      else current.write(bytes)
    }

    Function("listen") {
      val current = link
      if (current == null) tell(mapOf("type" to "closed", "reason" to "listen_failed")) else current.listen()
    }

    Function("close") {
      link?.close()
      link = null
    }

    OnDestroy {
      link?.close()
      link = null
    }
  }
}
