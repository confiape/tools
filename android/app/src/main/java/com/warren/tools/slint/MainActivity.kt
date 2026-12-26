package com.warren.tools.slint

import android.app.Activity
import android.app.NativeActivity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.ColorSpace
import android.graphics.ImageDecoder
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.net.ConnectivityManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Parcelable
import android.os.PowerManager
import android.provider.OpenableColumns
import android.provider.Settings
import android.util.Log
import android.webkit.MimeTypeMap
import android.view.ViewTreeObserver
import java.io.File
import java.io.IOException
import java.io.InputStream
import kotlin.concurrent.thread

/**
 * Window of the app, drawn by Rust. Its methods are what Rust asks from
 * Android, from any thread. See app/src/platform/android.rs.
 */
class MainActivity : NativeActivity() {
  /** Content for the document being created, on Android 9 and older. */
  private var toSave: ByteArray? = null
  private var sound: AudioTrack? = null

  private var awake: PowerManager.WakeLock? = null
  private var multicast: WifiManager.MulticastLock? = null

  @Volatile private var isLocalNetworkDenied = false

  private var isInFront = false

  /** Rust has drawn something. */
  private var isReady = false

  /** The surface is black until Rust draws, so the start screen of the system stays until then. */
  override fun onCreate(state: Bundle?) {
    super.onCreate(state)
    // Android 7 can only create it in this thread, and Rust copies from another one. Then it is kept.
    getSystemService(ClipboardManager::class.java)
    val observer = window.decorView.viewTreeObserver
    observer.addOnPreDrawListener(object : ViewTreeObserver.OnPreDrawListener {
      override fun onPreDraw(): Boolean {
        if (isReady) window.decorView.viewTreeObserver.removeOnPreDrawListener(this)
        return isReady
      }
    })
    window.decorView.postDelayed(::ready, 5000)
    // The list of recent apps gives the old intent again.
    if (state == null && intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0) receive(intent)
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    receive(intent)
  }

  /**
   * Takes what another app shares, which can be anything: it may even fail to be read.
   * Only files that other apps offer count, and not paths, which could be the ones of this app.
   */
  private fun receive(intent: Intent) {
    if (intent.action != Intent.ACTION_SEND && intent.action != Intent.ACTION_SEND_MULTIPLE) return
    try {
      val given = streams(intent)
      val uris = given.filter { it.scheme == ContentResolver.SCHEME_CONTENT }.distinct()
      val text = if (given.isEmpty()) sharedText(intent) else null
      when {
        uris.size > MAX_SHARED -> shared(null, emptyArray(), emptyArray(), emptyArray(), LongArray(0), "Son demasiados archivos. El máximo es $MAX_SHARED.")
        uris.isNotEmpty() -> thread {
          val allowed = uris.filter(::isAllowed)
          if (allowed.isEmpty()) shared(null, emptyArray(), emptyArray(), emptyArray(), LongArray(0), NO_ACCESS)
          else describe(allowed) { names, sizes, types -> shared(null, addresses(allowed), names, types, sizes, null) }
        }
        given.isNotEmpty() -> shared(null, emptyArray(), emptyArray(), emptyArray(), LongArray(0), NO_ACCESS)
        text != null && text.length > MAX_TEXT -> shared(null, emptyArray(), emptyArray(), emptyArray(), LongArray(0), "El texto es demasiado largo.")
        // In a thread, since Rust looks at it.
        text != null -> thread { shared(text, emptyArray(), emptyArray(), emptyArray(), LongArray(0), null) }
        else -> shared(null, emptyArray(), emptyArray(), emptyArray(), LongArray(0), null)
      }
    } catch (error: RuntimeException) {
      Log.w("Tools", "Could not read what was shared", error)
      shared(null, emptyArray(), emptyArray(), emptyArray(), LongArray(0), "No se pudo leer.")
    }
  }

  /** Some apps forget to give access to what they share. */
  private fun isAllowed(uri: Uri): Boolean = try {
    contentResolver.openFileDescriptor(uri, "r")?.close()
    true
  } catch (error: SecurityException) {
    Log.w("Tools", "No access to a shared file", error)
    false
  } catch (error: Exception) {
    // Its app failed for something else, and using it will tell.
    true
  }

  @Suppress("DEPRECATION")
  private fun streams(intent: Intent): List<Uri> {
    val extra: List<Any?> =
      if (intent.action == Intent.ACTION_SEND_MULTIPLE) intent.getParcelableArrayListExtra<Parcelable>(Intent.EXTRA_STREAM).orEmpty()
      else listOf(intent.getParcelableExtra<Parcelable>(Intent.EXTRA_STREAM))
    val uris = extra.filterIsInstance<Uri>()
    if (uris.isNotEmpty()) return uris
    val clip = intent.clipData ?: return emptyList()
    return List(clip.itemCount) { clip.getItemAt(it).uri }.filterNotNull()
  }

  private fun sharedText(intent: Intent): String? {
    val several = if (intent.action == Intent.ACTION_SEND_MULTIPLE) intent.getCharSequenceArrayListExtra(Intent.EXTRA_TEXT) else null
    val text = several?.joinToString("\n") ?: intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
    return text?.takeIf(String::isNotBlank)
  }

  private fun addresses(uris: List<Uri>) = uris.map(Uri::toString).toTypedArray()

  /** Slint can copy too, but a text that is too large ends the app there. */
  fun copy(text: String): Boolean = try {
    getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(null, text))
    true
  } catch (error: RuntimeException) {
    Log.w("Tools", "Could not copy", error)
    false
  }

  fun ready() = runOnUiThread { isReady = true }

  /** Answers with [filePicked]. */
  fun pickFile() = runOnUiThread {
    val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
    request(PICK, intent) { filePicked("", "", null, it) }
  }

  /**
   * Files that may be large, so they stay where they are. The types go with commas. Answers with
   * [filesPicked].
   */
  fun pickFiles(types: String, several: Boolean) = runOnUiThread {
    val all = types.split(',').toTypedArray()
    val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).putExtra(Intent.EXTRA_ALLOW_MULTIPLE, several)
    if (all.size == 1) intent.setType(all[0]) else intent.setType("*/*").putExtra(Intent.EXTRA_MIME_TYPES, all)
    request(PICK_SEVERAL, intent) { Log.w("Tools", it) }
  }

  fun libraryFolder(): String = applicationInfo.nativeLibraryDir

  /** Opens a file for Rust, which closes it. -1 if its app does not give it. */
  fun openFile(uri: String): Int = contentResolver.openFileDescriptor(Uri.parse(uri), "r")?.detachFd() ?: -1

  /** Writes as JPEG an image that Rust cannot read, already upright. */
  fun decodeImage(uri: String, path: String) {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) throw IOException("Android 9 or later is required")
    val bitmap = ImageDecoder.decodeBitmap(ImageDecoder.createSource(contentResolver, Uri.parse(uri))) { decoder, info, _ ->
      // The hardware one cannot be written. In sRGB, since the file will not have a profile.
      decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
      decoder.setTargetColorSpace(ColorSpace.get(ColorSpace.Named.SRGB))
      var sample = 1
      while (info.size.width.toLong() / sample * (info.size.height / sample) > MAX_PIXELS) sample *= 2
      decoder.setTargetSampleSize(sample)
    }
    try {
      File(path).outputStream().buffered().use { if (!bitmap.compress(Bitmap.CompressFormat.JPEG, 98, it)) throw IOException("Could not write the image") }
    } finally {
      bitmap.recycle()
    }
  }

  /** Copies a file to a folder of Downloads. Returns its address and its final name, in two lines. */
  fun publish(path: String, name: String, folder: String): String {
    if (!Downloads.isSupported) throw IOException("Android 10 or later is required")
    return lines(Downloads.insert(contentResolver, name, folder) { output -> File(path).inputStream().use { it.copyTo(output, 256 * 1024) } })
  }

  fun unpublish(uri: String) {
    contentResolver.delete(Uri.parse(uri), null, null)
  }

  fun freeFolder(name: String): String = Downloads.freeFolder(contentResolver, name)

  /** Answers with [fileSaved]. */
  fun saveFile(name: String, bytes: ByteArray) {
    if (Downloads.isSupported) {
      thread { save { lines(Downloads.insert(contentResolver, name, "") { it.write(bytes) }) } }
    } else runOnUiThread {
      toSave = bytes
      val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*").putExtra(Intent.EXTRA_TITLE, name)
      request(SAVE, intent) { fileSaved(null, it) }
    }
  }

  fun savesToDownloads(): Boolean = Downloads.isSupported

  /** What Rust expects of a saved file: its address and its name. */
  private fun lines(file: Pair<Uri, String>) = "${file.first}\n${file.second}"

  /** Why it could not, or null. The same for the next two. */
  fun openSaved(uri: String): String? = Opener.open(this, Uri.parse(uri))

  fun shareSaved(uris: Array<String>): String? = Opener.share(this, uris.map(Uri::parse))

  fun showDownloads(): String? = Opener.showDownloads(this)

  /** Something ended. The one who is looking at the app already sees it. */
  fun finished(title: String, text: String, uri: String?) = runOnUiThread { if (!isInFront) Opener.notify(this, title, text, uri) }

  override fun onResume() {
    super.onResume()
    isInFront = true
  }

  override fun onPause() {
    isInFront = false
    super.onPause()
  }

  /** Once, the first time that something can end while the user is in another app. */
  private fun askToNotify() {
    if (Opener.canNotify(this) || !isInFront) return
    val known = getPreferences(MODE_PRIVATE)
    if (known.getBoolean(ASKED, false)) return
    known.edit().putBoolean(ASKED, true).apply()
    requestPermissions(arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), NOTIFY_REQUEST)
  }

  fun setDownloading(active: Boolean) = runOnUiThread {
    if (active) askToNotify()
    DownloadService.setRunning(this, DownloadService.DOWNLOAD, active)
  }

  /** With the screen off, the processor would sleep in the middle of a file. */
  fun setTransferring(active: Boolean) = runOnUiThread {
    if (active) askToNotify()
    DownloadService.setRunning(this, DownloadService.TRANSFER, active)
    if (active) {
      if (awake == null) awake = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "tools:transfer")
      awake?.acquire(MAX_AWAKE)
    } else if (awake?.isHeld == true) awake?.release()
  }

  /** 0 is that it is allowed, 1 that the user has to answer, and 2 that they said no. */
  fun localNetwork(ask: Boolean): Int {
    if (Build.VERSION.SDK_INT < 37 || checkSelfPermission(LOCAL_NETWORK) == PackageManager.PERMISSION_GRANTED) return 0
    if (ask) {
      isLocalNetworkDenied = false
      runOnUiThread { requestPermissions(arrayOf(LOCAL_NETWORK), LOCAL_NETWORK_REQUEST) }
    }
    return if (isLocalNetworkDenied) 2 else 1
  }

  override fun onRequestPermissionsResult(request: Int, permissions: Array<String>, results: IntArray) {
    // Without results, something else interrupted the question.
    if (request == LOCAL_NETWORK_REQUEST) isLocalNetworkDenied = results.firstOrNull() != PackageManager.PERMISSION_GRANTED
  }

  /** Android drops the messages for all the devices of the network to save battery. */
  @Synchronized
  fun setMulticast(active: Boolean) {
    val lock = multicast ?: applicationContext.getSystemService(WifiManager::class.java).createMulticastLock("tools").also { multicast = it }
    if (active) lock.acquire() else if (lock.isHeld) lock.release()
  }

  /** The one that the user chose in the settings. */
  fun deviceName(): String =
    (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N_MR1) Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME) else null) ?: Build.MODEL

  /** Addresses of the DNS servers of the current network, one in each line. */
  fun dnsServers(): String {
    val manager = getSystemService(ConnectivityManager::class.java)
    return manager.getLinkProperties(manager.activeNetwork)?.dnsServers.orEmpty().mapNotNull { it.hostAddress?.substringBefore('%') }.joinToString("\n")
  }

  fun openUrl(url: String) = runOnUiThread {
    try {
      startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
    } catch (error: ActivityNotFoundException) {
      Log.w("Tools", "Nothing opens $url", error)
    }
  }

  /** Plays mono samples as an alarm, `times` times. */
  @Synchronized
  fun play(samples: ShortArray, rate: Int, times: Int) {
    stopSound()
    val attributes = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ALARM).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build()
    val format = AudioFormat.Builder().setSampleRate(rate).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build()
    sound = AudioTrack.Builder()
      .setAudioAttributes(attributes)
      .setAudioFormat(format)
      .setTransferMode(AudioTrack.MODE_STATIC)
      .setBufferSizeInBytes(samples.size * 2)
      .build()
      .apply {
        write(samples, 0, samples.size)
        if (times > 1) setLoopPoints(0, samples.size, times - 1)
        play()
      }
  }

  @Synchronized
  fun stopSound() {
    sound?.release()
    sound = null
  }

  private fun request(code: Int, intent: Intent, fail: (String) -> Unit) {
    try {
      @Suppress("DEPRECATION")
      startActivityForResult(intent, code)
    } catch (error: ActivityNotFoundException) {
      fail(error.message ?: "No app can do it")
    }
  }

  private fun save(write: () -> String) {
    try {
      fileSaved(write(), null)
    } catch (error: Exception) {
      Log.e("Tools", "Could not save the file", error)
      fileSaved(null, error.message ?: error.toString())
    }
  }

  @Deprecated("NativeActivity has no newer way")
  override fun onActivityResult(request: Int, result: Int, data: Intent?) {
    val uri = data?.data.takeIf { result == Activity.RESULT_OK }
    val bytes = toSave
    toSave = null
    when {
      request == PICK && uri != null -> thread { read(uri) }
      request == PICK_SEVERAL && result == Activity.RESULT_OK && data != null -> {
        val clip = data.clipData
        val uris = if (clip != null) List(clip.itemCount) { clip.getItemAt(it).uri } else listOfNotNull(data.data)
        thread { describe(uris) { names, sizes, _ -> filesPicked(addresses(uris), names, sizes) } }
      }
      request == SAVE && uri == null -> fileSaved(null, null)
      request == SAVE && uri != null && bytes != null -> thread {
        save {
          (contentResolver.openOutputStream(uri) ?: throw IOException("No output stream")).use { it.write(bytes) }
          lines(uri to (Downloads.nameOf(contentResolver, uri) ?: "archivo"))
        }
      }
    }
  }

  private fun describe(uris: List<Uri>, answer: (Array<String>, LongArray, Array<String>) -> Unit) {
    val names = Array(uris.size) { "archivo" }
    val types = Array(uris.size) { "" }
    val sizes = LongArray(uris.size) { -1 }
    uris.forEachIndexed { at, uri ->
      try {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use {
          if (it.moveToFirst()) {
            names[at] = it.getString(0) ?: "archivo"
            if (!it.isNull(1)) sizes[at] = it.getLong(1)
          }
        }
        types[at] = contentResolver.getType(uri) ?: ""
        // The tools go by the extension, and some apps leave it out.
        val extension = MimeTypeMap.getSingleton().getExtensionFromMimeType(types[at])
        if (extension != null && !names[at].substringAfterLast('.', "").matches(EXTENSION)) names[at] += ".$extension"
      } catch (error: RuntimeException) {
        // Its app failed. Opening it will tell if there is a real problem.
        Log.w("Tools", "Could not describe a file", error)
      }
    }
    answer(names, sizes, types)
  }

  private fun read(uri: Uri) {
    val name = Downloads.nameOf(contentResolver, uri) ?: "archivo"
    try {
      val bytes = (contentResolver.openInputStream(uri) ?: throw IOException("No input stream")).use(::readLimited)
      filePicked(name, contentResolver.getType(uri) ?: "", bytes, null)
    } catch (error: Exception) {
      Log.e("Tools", "Could not read the file", error)
      filePicked(name, "", null, error.message ?: error.toString())
    }
  }

  /** One byte more than allowed is enough for the tool to reject it. */
  private fun readLimited(input: InputStream): ByteArray {
    val output = java.io.ByteArrayOutputStream()
    val buffer = ByteArray(64 * 1024)
    while (output.size() <= MAX_FILE) {
      val count = input.read(buffer)
      if (count < 0) break
      output.write(buffer, 0, count)
    }
    return output.toByteArray()
  }

  override fun onDestroy() {
    stopSound()
    if (awake?.isHeld == true) awake?.release()
    super.onDestroy()
  }

  private external fun filePicked(name: String, mime: String, bytes: ByteArray?, error: String?)

  private external fun filesPicked(uris: Array<String>, names: Array<String>, sizes: LongArray)

  /** A text, or files, or neither and maybe the reason. */
  private external fun shared(text: String?, uris: Array<String>, names: Array<String>, types: Array<String>, sizes: LongArray, problem: String?)

  /** Address and name of the saved file, in two lines, or what failed, or neither if the user cancelled. */
  private external fun fileSaved(file: String?, error: String?)

  companion object {
    private const val PICK = 1
    private const val SAVE = 2
    private const val PICK_SEVERAL = 3
    private const val LOCAL_NETWORK_REQUEST = 4
    private const val NOTIFY_REQUEST = 5
    private const val ASKED = "asked to notify"
    private const val LOCAL_NETWORK = "android.permission.ACCESS_LOCAL_NETWORK"
    /** In case something never releases it. */
    private const val MAX_AWAKE = 30 * 60 * 1000L
    /** Four bytes of memory each. */
    private const val MAX_PIXELS = 50_000_000L
    private const val NO_ACCESS = "La aplicación no dio acceso al archivo."
    private const val MAX_SHARED = 1000
    private const val MAX_TEXT = 1_000_000
    private val EXTENSION = Regex("[A-Za-z0-9]{1,8}")
    private const val MAX_FILE = 50 * 1024 * 1024

    init {
      // NativeActivity also loads it, but that does not connect the methods above.
      System.loadLibrary("tools_slint")
    }
  }
}
