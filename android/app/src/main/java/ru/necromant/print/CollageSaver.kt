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
 * Writes results out of the app: a picture for the gallery or a PDF. Android
 * 10+ needs no permission; Android 8 and 9 write into the public folders, so
 * the screen asks for the old storage permission first.
 */
object CollageSaver {
    /** Blocking: call from a worker thread. */
    fun gallery(activity: Activity, layer: CollageView.Layer, name: String): Boolean = try {
        saveImage(activity, CollageView.render(layer, 1654), name)
    } catch (e: Exception) {
        false
    }

    /** One scan page as it was cropped: no sheet, no margins. */
    fun page(activity: Activity, bitmap: Bitmap, name: String): Boolean = try {
        saveImage(activity, bitmap, name)
    } catch (e: Exception) {
        false
    }

    private fun saveImage(activity: Activity, bitmap: Bitmap, name: String): Boolean = try {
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
        }
    } catch (e: Exception) {
        false
    } finally {
        bitmap.recycle()
    }

    /** Blocking: call from a worker thread. */
    fun pdf(activity: Activity, layer: CollageView.Layer, name: String): Boolean =
        savePdf(activity, name) { document ->
            val page = document.startPage(PdfDocument.PageInfo.Builder(595, 842, 1).create())
            page.canvas.drawColor(Color.WHITE)
            CollageView.drawLayer(page.canvas, RectF(0f, 0f, 595f, 842f), layer)
            document.finishPage(page)
        }

    /**
     * The scanned pages as they stand in the pre-print window: each one on its
     * own A4 sheet, turned and scaled the way it was arranged.
     */
    fun sheetsPdf(activity: Activity, sheets: List<SheetState>, name: String): Boolean =
        savePdf(activity, name) { document ->
            sheets.forEachIndexed { index, state ->
                val landscape = state.landscape
                val width = if (landscape) 842 else 595
                val height = if (landscape) 595 else 842
                val page = document.startPage(
                    PdfDocument.PageInfo.Builder(width, height, index + 1).create(),
                )
                page.canvas.drawColor(Color.WHITE)
                val rect = SheetRenderer.pageRect(width.toFloat(), height.toFloat(), landscape)
                SheetRenderer.draw(page.canvas, rect, state)
                document.finishPage(page)
            }
        }

    private fun savePdf(
        activity: Activity,
        name: String,
        fill: (PdfDocument) -> Unit,
    ): Boolean = try {
        val document = PdfDocument()
        fill(document)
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
