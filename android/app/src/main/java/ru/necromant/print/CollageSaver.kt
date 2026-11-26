package ru.necromant.print

import android.app.Activity
import android.content.ContentValues
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.RectF
import android.graphics.pdf.PdfDocument
import android.media.MediaScannerConnection
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import java.io.File
import java.io.FileOutputStream

/**
 * Writes a collage out of the app: a picture for the gallery or a one-page PDF.
 * Android 10+ needs no permission; Android 8 and 9 write into the public
 * folders, so the screen asks for the old storage permission first.
 */
object CollageSaver {
    /** Blocking: call from a worker thread. */
    fun gallery(activity: Activity, layer: CollageView.Layer, name: String): Boolean = try {
        val bitmap = CollageView.render(layer, 1654)
        if (Build.VERSION.SDK_INT >= 29) {
            val values = ContentValues().apply {
                put(MediaStore.Images.Media.DISPLAY_NAME, "$name.png")
                put(MediaStore.Images.Media.MIME_TYPE, "image/png")
                put(
                    MediaStore.Images.Media.RELATIVE_PATH,
                    Environment.DIRECTORY_PICTURES + "/Necromant",
                )
                put(MediaStore.Images.Media.IS_PENDING, 1)
            }
            val uri = activity.contentResolver.insert(
                MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                values,
            )
            if (uri != null) {
                activity.contentResolver.openOutputStream(uri)?.use {
                    bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)
                }
                values.clear()
                values.put(MediaStore.Images.Media.IS_PENDING, 0)
                activity.contentResolver.update(uri, values, null, null)
            }
            uri != null
        } else {
            val dir = File(
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_PICTURES),
                "Necromant",
            ).apply { mkdirs() }
            val file = File(dir, "$name.png")
            FileOutputStream(file).use {
                bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)
            }
            MediaScannerConnection.scanFile(
                activity,
                arrayOf(file.absolutePath),
                arrayOf("image/png"),
                null,
            )
            true
        }.also { bitmap.recycle() }
    } catch (e: Exception) {
        false
    }

    /** Blocking: call from a worker thread. */
    fun pdf(activity: Activity, layer: CollageView.Layer, name: String): Boolean = try {
        val document = PdfDocument()
        val page = document.startPage(PdfDocument.PageInfo.Builder(595, 842, 1).create())
        page.canvas.drawColor(Color.WHITE)
        CollageView.drawLayer(page.canvas, RectF(0f, 0f, 595f, 842f), layer)
        document.finishPage(page)
        if (Build.VERSION.SDK_INT >= 29) {
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, "$name.pdf")
                put(MediaStore.Downloads.MIME_TYPE, "application/pdf")
                put(
                    MediaStore.Downloads.RELATIVE_PATH,
                    Environment.DIRECTORY_DOWNLOADS + "/Necromant",
                )
                put(MediaStore.Downloads.IS_PENDING, 1)
            }
            val uri = activity.contentResolver.insert(
                MediaStore.Downloads.EXTERNAL_CONTENT_URI,
                values,
            )
            if (uri != null) {
                activity.contentResolver.openOutputStream(uri)?.use { document.writeTo(it) }
                values.clear()
                values.put(MediaStore.Downloads.IS_PENDING, 0)
                activity.contentResolver.update(uri, values, null, null)
            }
            document.close()
            uri != null
        } else {
            val dir = File(
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                "Necromant",
            ).apply { mkdirs() }
            val file = File(dir, "$name.pdf")
            FileOutputStream(file).use { document.writeTo(it) }
            MediaScannerConnection.scanFile(
                activity,
                arrayOf(file.absolutePath),
                arrayOf("application/pdf"),
                null,
            )
            document.close()
            true
        }
    } catch (e: Exception) {
        false
    }
}
