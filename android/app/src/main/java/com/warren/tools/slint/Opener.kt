package com.warren.tools.slint

import android.Manifest
import android.app.Activity
import android.app.DownloadManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.webkit.MimeTypeMap
import android.widget.Toast
import java.io.FileNotFoundException

/**
 * Gives to other apps the files that this one saved. The functions that can fail return
 * the reason, for the user, or null.
 */
object Opener {
  private const val NOTHING_OPENS = "ninguna aplicación abre este tipo de archivo"
  /** More addresses than this may not fit in a message between apps. */
  private const val MAX_SHARED = 500
  private const val CHANNEL = "finished"
  /** Text that Android does not know as such. */
  private val TEXTS = setOf("yaml", "yml", "toml", "ini", "conf", "env", "log", "md", "sql", "sum")

  fun open(context: Context, uri: Uri): String? = attempt {
    context.contentResolver.openFileDescriptor(uri, "r")?.close()
    context.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri, typeOf(context, uri)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK))
  }

  fun share(context: Context, uris: List<Uri>): String? {
    if (uris.size > MAX_SHARED) return "son demasiados archivos para compartirlos a la vez; el máximo es $MAX_SHARED"
    return attempt {
      val types = uris.map { typeOf(context, it) }.distinct()
      val families = types.map { it.substringBefore('/') }.distinct()
      val intent = if (uris.size == 1) Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM, uris[0])
      else Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(uris))
      intent.type = types.singleOrNull() ?: families.singleOrNull()?.let { "$it/*" } ?: "*/*"
      // The permission to read them goes with this.
      intent.clipData = ClipData.newRawUri(null, uris[0]).apply { uris.drop(1).forEach { addItem(ClipData.Item(it)) } }
      intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      val own = arrayOf(ComponentName(context, MainActivity::class.java))
      context.startActivity(Intent.createChooser(intent, null).putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, own))
    }
  }

  fun showDownloads(context: Context): String? = attempt { context.startActivity(Intent(DownloadManager.ACTION_VIEW_DOWNLOADS)) }

  private fun attempt(action: () -> Unit): String? = try {
    action()
    null
  } catch (error: ActivityNotFoundException) {
    NOTHING_OPENS
  } catch (error: FileNotFoundException) {
    "el archivo se movió o se borró"
  } catch (error: Exception) {
    Log.w("Tools", "Could not open a file", error)
    "el sistema no lo permitió"
  }

  private fun typeOf(context: Context, uri: Uri): String {
    val known = context.contentResolver.getType(uri)
    if (known != null && known != "application/octet-stream") return known
    val extension = Downloads.nameOf(context.contentResolver, uri)?.substringAfterLast('.', "")?.lowercase()
    if (extension in TEXTS) return "text/plain"
    return MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension) ?: known ?: "application/octet-stream"
  }

  fun canNotify(context: Context) =
    Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

  /** Pressing it opens the file, or the app when there are several and so no address. */
  fun notify(context: Context, title: String, text: String, uri: String?) {
    if (!canNotify(context)) return
    val target = if (uri != null) Intent(context, OpenActivity::class.java).setData(Uri.parse(uri)) else Intent(context, MainActivity::class.java)
    val open = PendingIntent.getActivity(context, 1, target, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    val manager = context.getSystemService(NotificationManager::class.java)
    val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      manager.createNotificationChannel(NotificationChannel(CHANNEL, context.getString(R.string.finished_channel), NotificationManager.IMPORTANCE_DEFAULT))
      Notification.Builder(context, CHANNEL)
    } else {
      @Suppress("DEPRECATION")
      Notification.Builder(context)
    }
    val notification = builder.setSmallIcon(android.R.drawable.stat_sys_download_done).setContentTitle(title).setContentText(text).setContentIntent(open).setAutoCancel(true).build()
    // Another number than the one of DownloadService. The last one replaces the previous.
    manager.notify(2, notification)
  }
}

/** Has no window: only opens the file of a notification, or says why it cannot. Not for other apps. */
class OpenActivity : Activity() {
  override fun onCreate(state: Bundle?) {
    super.onCreate(state)
    val problem = intent.data?.let { Opener.open(this, it) }
    if (problem != null) Toast.makeText(this, "No se pudo abrir: $problem", Toast.LENGTH_LONG).show()
    finish()
  }
}
