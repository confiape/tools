package com.warren.tools.slint

import android.annotation.TargetApi
import android.content.ContentResolver
import android.content.ContentValues
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import java.io.File
import java.io.IOException
import java.io.OutputStream

/**
 * Saves files straight to the Downloads folder.
 *
 * The system file picker runs as another app, and on phones with little memory
 * Android can kill this one meanwhile. The picker then creates the file, but
 * nothing is left to write it, so it stays empty.
 */
object Downloads {
  /** Without a storage permission, apps can only add to Downloads from Android 10. */
  val isSupported get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q

  /**
   * Returns the final name, which changes if it was taken. The file becomes
   * visible only once complete, and is deleted on failure.
   */
  @TargetApi(Build.VERSION_CODES.Q)
  fun add(resolver: ContentResolver, name: String, write: (OutputStream) -> Unit): String = insert(resolver, name, "", write).second

  /** Same, in a folder such as "a/b", which is created. Also returns the address. */
  @TargetApi(Build.VERSION_CODES.Q)
  fun insert(resolver: ContentResolver, name: String, folder: String, write: (OutputStream) -> Unit): Pair<Uri, String> {
    // No media type: Android takes it from the name. One that does not match the
    // extension turns repeated names into "file.txt (1)" instead of "file (1).txt".
    val values = ContentValues().apply {
      put(MediaStore.Downloads.DISPLAY_NAME, name)
      put(MediaStore.Downloads.IS_PENDING, 1)
      if (folder.isNotEmpty()) put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/$folder")
    }
    val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: throw IOException("Could not create the file")
    try {
      (resolver.openOutputStream(uri) ?: throw IOException("No output stream")).use(write)
      val published = ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }
      if (resolver.update(uri, published, null, null) != 1) throw IOException("Could not publish the file")
    } catch (error: Exception) {
      resolver.delete(uri, null, null)
      throw error
    }
    return uri to (nameOf(resolver, uri) ?: name)
  }

  /** The name with a number if there is something with it, as far as this app can see. */
  @TargetApi(Build.VERSION_CODES.Q)
  fun freeFolder(resolver: ContentResolver, name: String): String {
    val downloads = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
    fun isFree(name: String): Boolean {
      val path = "${Environment.DIRECTORY_DOWNLOADS}/$name/"
      val own = resolver.query(MediaStore.Downloads.EXTERNAL_CONTENT_URI, arrayOf(MediaStore.Downloads._ID), "${MediaStore.Downloads.RELATIVE_PATH} = ?", arrayOf(path), null)
      return !File(downloads, name).exists() && own?.use { it.count == 0 } != false
    }
    return if (isFree(name)) name else generateSequence(1) { it + 1 }.map { "$name ($it)" }.first(::isFree)
  }

  fun nameOf(resolver: ContentResolver, uri: Uri): String? =
    resolver.query(uri, arrayOf(MediaStore.MediaColumns.DISPLAY_NAME), null, null, null)?.use {
      if (it.moveToFirst()) it.getString(0) else null
    }
}
