package com.warren.tools.slint

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log

/**
 * Does no work itself: while it runs, Android lets a download, or a transfer
 * between devices, go on with the app in the background. Without it, the network is cut after a few seconds.
 */
class DownloadService : Service() {
  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        startForeground(1, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
      } else {
        startForeground(1, notification())
      }
    } catch (error: Exception) {
      // The app went to the background too soon, or used up its daily hours.
      Log.w("Tools", "The download has no foreground service", error)
      stopSelf()
    }
    return START_NOT_STICKY
  }

  /** Android 15 allows six hours a day. Not stopping here would crash the app. */
  override fun onTimeout(startId: Int, fgsType: Int) = stopSelf()

  private fun notification(): Notification {
    val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
    val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      val channel = NotificationChannel("downloads", getString(R.string.downloads_channel), NotificationManager.IMPORTANCE_LOW)
      getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
      Notification.Builder(this, channel.id)
    } else {
      @Suppress("DEPRECATION")
      Notification.Builder(this)
    }
    return builder
      .setSmallIcon(android.R.drawable.stat_sys_download)
      .setContentTitle(getString(if (DOWNLOAD in active) R.string.downloading_video else R.string.transferring))
      .setContentIntent(open)
      .setOngoing(true)
      .build()
  }

  companion object {
    const val DOWNLOAD = "download"
    const val TRANSFER = "transfer"

    /** What needs it now. Only used from the main thread. */
    private val active = mutableSetOf<String>()

    /** `startService` and not `startForegroundService`, which crashes the app if stopped at once. */
    fun setRunning(context: Context, work: String, running: Boolean) {
      if (running) active.add(work) else active.remove(work)
      val intent = Intent(context, DownloadService::class.java)
      try {
        if (active.isNotEmpty()) context.startService(intent) else context.stopService(intent)
      } catch (error: IllegalStateException) {
        Log.w("Tools", "The download has no foreground service", error)
      }
    }
  }
}
