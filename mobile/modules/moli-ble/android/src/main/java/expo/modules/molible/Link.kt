package expo.modules.molible

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelUuid
import android.util.Base64
import java.util.UUID

/**
 * One Bluetooth link to a Matter device being paired: scan for the device of
 * the code (its discriminator in the 0xFFF6 service data), connect, open the
 * Matter service, then write to C1 and relay C2's indications. Every step is
 * told to the page; the first failure closes the link, once.
 *
 * Permissions (BLUETOOTH_SCAN / BLUETOOTH_CONNECT, or location before
 * Android 12) are asked by the app before `start` (src/ble.ts).
 */
@SuppressLint("MissingPermission")
internal class Link(
  private val context: Context,
  private val discriminator: Int,
  private val short: Boolean,
  private val tell: (Map<String, Any?>) -> Unit,
) {
  companion object {
    val SERVICE: ParcelUuid = ParcelUuid.fromString("0000fff6-0000-1000-8000-00805f9b34fb")
    val C1: UUID = UUID.fromString("18ee2ef5-263d-4559-959f-4f9c429f9d11")
    val C2: UUID = UUID.fromString("18ee2ef5-263d-4559-959f-4f9c429f9d12")
    val CCCD: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")
    const val SCAN_MS = 60_000L
    const val MTU = 247

    fun available(context: Context): Boolean =
      context.packageManager.hasSystemFeature(PackageManager.FEATURE_BLUETOOTH_LE) &&
        (context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager)?.adapter != null
  }

  private val handler = Handler(Looper.getMainLooper())
  private val adapter = (context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager)?.adapter
  private var scanning = false
  private var gatt: BluetoothGatt? = null
  private var c1: BluetoothGattCharacteristic? = null
  private var c2: BluetoothGattCharacteristic? = null
  private var advert: ByteArray? = null
  @Volatile private var over = false

  private val gaveUp = Runnable { if (gatt == null) fail("not_found") }

  fun start() {
    val adapter = adapter ?: return fail("no_bluetooth")
    if (!adapter.isEnabled) return fail("bluetooth_off")
    val scanner = adapter.bluetoothLeScanner ?: return fail("bluetooth_off")
    // Service data: opcode 0, then the 12-bit discriminator, little-endian.
    val d = discriminator
    val prefix = if (short) byteArrayOf(0, 0, (d shr 8).toByte()) else byteArrayOf(0, (d and 0xff).toByte(), (d shr 8).toByte())
    val mask = if (short) byteArrayOf(0xff.toByte(), 0, 0x0f) else byteArrayOf(0xff.toByte(), 0xff.toByte(), 0x0f)
    val filter = ScanFilter.Builder().setServiceData(SERVICE, prefix, mask).build()
    val settings = ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build()
    try {
      scanner.startScan(listOf(filter), settings, scan)
      scanning = true
    } catch (_: SecurityException) {
      return fail("cancelled")
    }
    handler.postDelayed(gaveUp, SCAN_MS)
  }

  private fun matches(data: ByteArray): Boolean {
    if (data.size < 8 || data[0].toInt() != 0) return false
    val found = (data[1].toInt() and 0xff) or ((data[2].toInt() and 0x0f) shl 8)
    return if (short) found shr 8 == discriminator shr 8 else found == discriminator
  }

  private val scan = object : ScanCallback() {
    override fun onScanResult(callbackType: Int, result: ScanResult) {
      if (over || gatt != null) return
      val data = result.scanRecord?.getServiceData(SERVICE) ?: return
      if (!matches(data)) return
      advert = data
      stopScan()
      handler.removeCallbacks(gaveUp)
      gatt = result.device.connectGatt(context, false, callback, BluetoothDevice.TRANSPORT_LE)
    }

    override fun onScanFailed(errorCode: Int) = fail("scan_failed")
  }

  private val callback = object : BluetoothGattCallback() {
    override fun onConnectionStateChange(g: BluetoothGatt, status: Int, newState: Int) {
      when (newState) {
        // A larger MTU first: BTP fragments then carry up to 244 bytes.
        BluetoothProfile.STATE_CONNECTED -> if (!g.requestMtu(MTU)) g.discoverServices()
        BluetoothProfile.STATE_DISCONNECTED -> fail(if (c1 == null) "connect_failed" else "lost")
      }
    }

    override fun onMtuChanged(g: BluetoothGatt, mtu: Int, status: Int) {
      g.discoverServices()
    }

    override fun onServicesDiscovered(g: BluetoothGatt, status: Int) {
      val service = g.getService(SERVICE.uuid)
      c1 = service?.getCharacteristic(C1)
      c2 = service?.getCharacteristic(C2)
      if (status != BluetoothGatt.GATT_SUCCESS || c1 == null || c2 == null) return fail("no_matter_service")
      tell(mapOf("type" to "connected", "advert" to advert?.let { Base64.encodeToString(it, Base64.NO_WRAP) }))
    }

    override fun onCharacteristicWrite(g: BluetoothGatt, ch: BluetoothGattCharacteristic, status: Int) {
      if (status == BluetoothGatt.GATT_SUCCESS) tell(mapOf("type" to "written")) else fail("write_failed")
    }

    override fun onDescriptorWrite(g: BluetoothGatt, descriptor: BluetoothGattDescriptor, status: Int) {
      if (status == BluetoothGatt.GATT_SUCCESS) tell(mapOf("type" to "listening")) else fail("listen_failed")
    }

    override fun onCharacteristicChanged(g: BluetoothGatt, ch: BluetoothGattCharacteristic, value: ByteArray) {
      if (ch.uuid == C2) indication(value)
    }

    @Deprecated("Before Android 13")
    @Suppress("DEPRECATION")
    override fun onCharacteristicChanged(g: BluetoothGatt, ch: BluetoothGattCharacteristic) {
      if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU && ch.uuid == C2) indication(ch.value ?: return)
    }
  }

  private fun indication(value: ByteArray) {
    if (!over) tell(mapOf("type" to "indication", "data" to Base64.encodeToString(value, Base64.NO_WRAP)))
  }

  @Suppress("DEPRECATION")
  fun write(bytes: ByteArray) {
    val g = gatt
    val ch = c1
    if (over || g == null || ch == null) return fail("write_failed")
    val started = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      g.writeCharacteristic(ch, bytes, BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT) == BluetoothGatt.GATT_SUCCESS
    } else {
      ch.writeType = BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT
      ch.value = bytes
      g.writeCharacteristic(ch)
    }
    if (!started) fail("write_failed")
  }

  @Suppress("DEPRECATION")
  fun listen() {
    val g = gatt
    val ch = c2
    val descriptor = ch?.getDescriptor(CCCD)
    if (over || g == null || ch == null || descriptor == null) return fail("listen_failed")
    if (!g.setCharacteristicNotification(ch, true)) return fail("listen_failed")
    val value = BluetoothGattDescriptor.ENABLE_INDICATION_VALUE
    val started = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      g.writeDescriptor(descriptor, value) == BluetoothGatt.GATT_SUCCESS
    } else {
      descriptor.value = value
      g.writeDescriptor(descriptor)
    }
    if (!started) fail("listen_failed")
  }

  private fun stopScan() {
    if (!scanning) return
    scanning = false
    try {
      adapter?.bluetoothLeScanner?.stopScan(scan)
    } catch (_: SecurityException) {
      // Permission withdrawn meanwhile: the scan is gone with it.
    } catch (_: IllegalStateException) {
      // Bluetooth turned off meanwhile.
    }
  }

  private fun release() {
    handler.removeCallbacks(gaveUp)
    stopScan()
    gatt?.let {
      try {
        it.disconnect()
        it.close()
      } catch (_: SecurityException) {
        // Permission withdrawn meanwhile.
      }
    }
    gatt = null
  }

  /** The link failed: told once, then everything is let go. */
  private fun fail(reason: String) {
    if (over) return
    over = true
    release()
    tell(mapOf("type" to "closed", "reason" to reason))
  }

  /** The page is done with the link (paired, failed or stopped). */
  fun close() {
    if (over) return
    over = true
    release()
  }
}
