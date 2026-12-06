package ru.necromant.print

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.pdf.PdfDocument
import android.graphics.pdf.PdfRenderer
import android.net.Uri
import android.os.ParcelFileDescriptor
import com.tom_roush.pdfbox.multipdf.PDFMergerUtility
import java.io.File

/**
 * Задания, подготовленные заранее: файлы лежат в папке приложения, печатаются
 * по одному, когда принтер доступен, и складываются в один PDF.
 */
object QueueStore {

    class Item(val id: String, val name: String, val file: File, val pages: Int)

    fun dir(context: Context): File {
        val folder = File(context.filesDir, "queue")
        if (!folder.isDirectory) folder.mkdirs()
        return folder
    }

    fun items(context: Context): List<Item> =
        dir(context).listFiles()
            ?.filter { it.extension.equals("pdf", true) }
            ?.sortedBy { it.name }
            ?.map { file ->
                val id = file.nameWithoutExtension
                Item(id, nameOf(file), file, pages(file))
            }
            ?: emptyList()

    private fun nameOf(file: File): String {
        // The stored name is "<id>__<original>.pdf": the person sees the second
        // half, the queue keeps the first as its key.
        val base = file.nameWithoutExtension
        val cut = base.indexOf("__")
        return if (cut >= 0) base.substring(cut + 2) else base
    }

    private fun pages(file: File): Int = try {
        ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY).use { pfd ->
            PdfRenderer(pfd).use { it.pageCount }
        }
    } catch (e: Exception) {
        0
    }

    /** Take a document (or a photo) into the queue. Returns null on failure. */
    fun add(context: Context, uri: Uri, displayName: String): Item? {
        val raw = try {
            context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
        } catch (e: Exception) {
            null
        } ?: return null
        val isPdf = raw.size > 4 && raw[0] == '%'.code.toByte() && raw[1] == 'P'.code.toByte()
        val pdf = if (isPdf) raw else imageToPdf(raw) ?: return null
        return addBytes(context, pdf, displayName)
    }

    /** A job the app already prepared (print preview) goes straight to the queue. */
    fun addBytes(context: Context, pdf: ByteArray, displayName: String): Item? {
        val clean = displayName.substringBeforeLast('.').ifBlank { context.getString(R.string.print_document_lower) }
        val id = System.currentTimeMillis().toString()
        val file = File(dir(context), id + "__" + clean.replace(Regex("[/\\\\:*?\"<>|]"), "_") + ".pdf")
        file.writeBytes(pdf)
        return Item(id, clean, file, pages(file))
    }

    /** A photo becomes one A4 page, white margins included. */
    private fun imageToPdf(raw: ByteArray): ByteArray? = try {
        val bitmap: Bitmap = android.graphics.BitmapFactory.decodeByteArray(raw, 0, raw.size)
            ?: return null
        val scale = minOf(1f, 2400f / bitmap.width)
        val width = (bitmap.width * scale).toInt()
        val height = (bitmap.height * scale).toInt()
        val document = PdfDocument()
        val page = document.startPage(
            PdfDocument.PageInfo.Builder(width, height, 1).create(),
        )
        page.canvas.drawColor(Color.WHITE)
        page.canvas.drawBitmap(
            Bitmap.createScaledBitmap(bitmap, width, height, true),
            0f, 0f, null,
        )
        document.finishPage(page)
        val out = java.io.ByteArrayOutputStream()
        document.writeTo(out)
        document.close()
        out.toByteArray()
    } catch (e: Exception) {
        null
    }

    fun remove(item: Item) {
        item.file.delete()
    }

    /** A job that printed leaves the queue by its id. */
    fun removeById(context: Context, id: String) {
        items(context).firstOrNull { it.id == id }?.let { it.file.delete() }
    }

    fun clear(context: Context) {
        dir(context).listFiles()?.forEach { it.delete() }
    }

    /** All jobs as one file, page after page. */
    fun merge(context: Context, list: List<Item>): File? {
        if (list.isEmpty()) return null
        val target = File(context.cacheDir, context.getString(R.string.qs_temp, System.currentTimeMillis()))
        val merger = PDFMergerUtility()
        list.forEach { merger.addSource(it.file) }
        merger.destinationFileName = target.absolutePath
        return try {
            merger.mergeDocuments(null)
            target
        } catch (e: Exception) {
            null
        }
    }
}
