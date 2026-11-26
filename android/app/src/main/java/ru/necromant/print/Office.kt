package ru.necromant.print

import android.app.Activity
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.pdf.PdfRenderer
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.print.LocalLayoutCallback
import android.print.LocalWriteCallback
import android.print.PageRange
import android.print.PrintAttributes
import android.print.PrintDocumentInfo
import android.util.Base64
import android.util.Log
import android.view.ViewGroup
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import com.tom_roush.pdfbox.io.MemoryUsageSetting
import com.tom_roush.pdfbox.multipdf.PDFMergerUtility
import java.io.File

/**
 * A document becomes a PDF on the phone inside an off-screen WebView, and
 * Android's own print adapter writes the PDF. No computer, no internet, no
 * cloud service: every converter ships inside the app.
 */
object Office {
    private const val TAG = "Office"

    /** Local origin for the converter page, so scripts and the WASM module load. */
    private const val ORIGIN = "https://necromant.local"

    private val extensions = listOf(
        ".doc", ".docx", ".rtf",
        ".xls", ".xlsx", ".ods", ".csv", ".tsv",
        ".txt", ".text", ".log", ".md", ".markdown",
        ".html", ".htm",
    )

    fun isOffice(mime: String, name: String): Boolean {
        val lower = name.lowercase()
        if (extensions.any { lower.endsWith(it) }) return true
        return mime.startsWith("application/vnd.openxmlformats-officedocument") ||
            mime.startsWith("application/vnd.oasis.opendocument.spreadsheet") ||
            mime in setOf(
                "application/msword",
                "application/vnd.ms-excel",
                "application/rtf",
                "text/rtf",
                "text/csv",
                "text/tab-separated-values",
                "text/plain",
                "text/markdown",
                "text/x-markdown",
                "text/html",
            )
    }

    /** What the sheet's page setup asks for; the print dialog must follow it. */
    private data class SheetMeta(
        val landscape: Boolean,
        val leftMm: Float,
        val rightMm: Float,
        val topMm: Float,
        val bottomMm: Float,
        val scale: Float,
        val fit: Boolean,
        val orientations: String,
    )

    /** Page setup of the first worksheet: orientation, margins, scale. */
    private fun sheetMeta(activity: Activity, uri: Uri): SheetMeta {
        var landscape = false
        var left = 12.7f
        var right = 12.7f
        var top = 10f
        var bottom = 10f
        var scale = 1f
        var fit = false
        val flags = sortedMapOf<Int, String>()
        try {
            activity.contentResolver.openInputStream(uri)?.use { input ->
                java.util.zip.ZipInputStream(input).use { zip ->
                    var entry = zip.nextEntry
                    while (entry != null) {
                        val match = Regex("xl/worksheets/sheet(\\d+)\\.xml").find(entry.name)
                        if (match != null) {
                            val index = match.groupValues[1].toIntOrNull() ?: 0
                            val text = zip.readBytes().toString(Charsets.UTF_8)
                            val sheetLandscape = text.contains("orientation=\"landscape\"")
                            flags[index] = if (sheetLandscape) "L" else "P"
                            if (index == 1) {
                                landscape = sheetLandscape
                                Regex("<pageMargins[^>]*>").find(text)?.value?.let { tag ->
                                    fun inch(attr: String): Float? = Regex("$attr=\"([0-9.]+)\"")
                                        .find(tag)?.groupValues?.get(1)?.toFloatOrNull()
                                    inch("left")?.let { left = it * 25.4f }
                                    inch("right")?.let { right = it * 25.4f }
                                    inch("top")?.let { top = it * 25.4f }
                                    inch("bottom")?.let { bottom = it * 25.4f }
                                }
                                Regex("<pageSetup[^>]*>").find(text)?.value?.let { tag ->
                                    Regex("scale=\"(\\d+)\"").find(tag)?.groupValues?.get(1)
                                        ?.toFloatOrNull()?.let { scale = it / 100f }
                                }
                                fit = text.contains("fitToPage=\"1\"") ||
                                    Regex("<pageSetup[^>]*fitToWidth=\"1\"").containsMatchIn(text) ||
                                    Regex("<pageSetup[^>]*fitToHeight=\"1\"").containsMatchIn(text)
                            }
                        }
                        entry = zip.nextEntry
                    }
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "sheetMeta: ${e.message}")
        }
        return SheetMeta(
            landscape, left, right, top, bottom, scale, fit,
            flags.values.joinToString(","),
        )
    }

    /** Convert `uri` into an A4 PDF in the cache folder. Callback comes on the UI thread. */
    fun convert(activity: Activity, uri: Uri, name: String, done: (File?, String?) -> Unit) {
        val lower = name.lowercase()
        val kind = when {
            lower.endsWith(".docx") -> "docx"
            lower.endsWith(".doc") -> "doc"
            lower.endsWith(".rtf") -> "rtf"
            lower.endsWith(".xlsx") -> "xlsx"
            lower.endsWith(".xls") -> "xls"
            lower.endsWith(".ods") -> "ods"
            lower.endsWith(".csv") -> "csv"
            lower.endsWith(".tsv") -> "tsv"
            lower.endsWith(".md") || lower.endsWith(".markdown") -> "md"
            lower.endsWith(".html") || lower.endsWith(".htm") -> "html"
            lower.endsWith(".txt") || lower.endsWith(".text") || lower.endsWith(".log") -> "txt"
            else -> {
                done(null, "Этот формат пока не печатается.")
                return
            }
        }
        val meta = if (kind == "xlsx") {
            sheetMeta(activity, uri)
        } else {
            SheetMeta(false, 12.7f, 12.7f, 10f, 10f, 1f, false, "")
        }
        val flags = meta.orientations.split(',').filter { it.isNotEmpty() }
        if (kind == "xlsx" && flags.size > 1 && flags.any { it == "L" }) {
            // Mixed portrait and landscape sheets cannot share one page size:
            // print each sheet alone and merge the PDFs back into one file.
            renderSheets(activity, uri, kind, meta, flags, done)
        } else {
            renderOne(activity, uri, kind, meta, -1, meta.landscape, done)
        }
    }

    private fun renderSheets(
        activity: Activity,
        uri: Uri,
        kind: String,
        meta: SheetMeta,
        flags: List<String>,
        done: (File?, String?) -> Unit,
    ) {
        val files = mutableListOf<File>()
        fun next(index: Int) {
            if (index >= flags.size) {
                merge(activity, files, done)
                return
            }
            renderOne(activity, uri, kind, meta, index, flags[index] == "L") { file, error ->
                if (file == null) {
                    files.forEach { it.delete() }
                    done(null, error)
                    return@renderOne
                }
                files.add(file)
                next(index + 1)
            }
        }
        next(0)
    }

    private fun merge(activity: Activity, files: List<File>, done: (File?, String?) -> Unit) {
        Thread {
            val handler = Handler(Looper.getMainLooper())
            try {
                val out = File(activity.cacheDir, "office-${System.currentTimeMillis()}.pdf")
                val merger = PDFMergerUtility()
                files.forEach { merger.addSource(it) }
                merger.destinationFileName = out.absolutePath
                merger.mergeDocuments(MemoryUsageSetting.setupMainMemoryOnly())
                files.forEach { it.delete() }
                handler.post { done(out, null) }
            } catch (e: Exception) {
                handler.post { done(null, "Склейка PDF не удалась: ${e.message}") }
            }
        }.start()
    }

    private fun renderOne(
        activity: Activity,
        uri: Uri,
        kind: String,
        meta: SheetMeta,
        onlyIndex: Int,
        landscape: Boolean,
        done: (File?, String?) -> Unit,
    ) {
        val density = activity.resources.displayMetrics.density
        val web = WebView(activity).apply {
            settings.javaScriptEnabled = true
            settings.allowFileAccess = true
            settings.domStorageEnabled = true
        }
        val root = activity.window.decorView as ViewGroup
        root.addView(
            web,
            0,
            FrameLayout.LayoutParams(
                ((if (landscape) 1123 else 794) * density).toInt(),
                ((if (landscape) 794 else 1123) * density).toInt(),
            ),
        )

        val ui = Handler(Looper.getMainLooper())
        var finished = false
        fun finish(file: File?, error: String?) {
            if (finished) return
            finished = true
            ui.post {
                (web.parent as? ViewGroup)?.removeView(web)
                web.destroy()
            }
            done(file, error)
        }

        ui.postDelayed({ finish(null, "Конвертация не уложилась в минуту") }, 60_000)

        web.webViewClient = object : WebViewClient() {
            /** Serves the converter page and its files from the app itself. */
            override fun shouldInterceptRequest(
                view: WebView?,
                request: WebResourceRequest?,
            ): WebResourceResponse? {
                val url = request?.url ?: return null
                if (url.host != "necromant.local") return null
                val path = url.path.orEmpty().trimStart('/')
                val asset = if (path.isEmpty() || path == "converter.html") "converter.html" else path
                if (asset.contains("..")) return null
                val stream = try {
                    activity.assets.open(asset)
                } catch (e: Exception) {
                    return null
                }
                val mime = when {
                    asset.endsWith(".html") -> "text/html"
                    asset.endsWith(".js") -> "text/javascript"
                    asset.endsWith(".wasm") -> "application/wasm"
                    asset.endsWith(".css") -> "text/css"
                    asset.endsWith(".json") -> "application/json"
                    asset.endsWith(".png") -> "image/png"
                    else -> "application/octet-stream"
                }
                val text = mime.startsWith("text/") || mime == "application/json"
                return WebResourceResponse(mime, if (text) "utf-8" else null, stream)
            }

            override fun onPageFinished(view: WebView?, url: String?) {
                val bytes = try {
                    activity.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                } catch (e: Exception) {
                    null
                }
                if (bytes == null) {
                    finish(null, "Файл не читается")
                    return
                }
                val encoded = Base64.encodeToString(bytes, Base64.NO_WRAP)
                val call = when (kind) {
                    "docx" -> "convertBase64('$encoded')"
                    "doc" -> "convertDoc('$encoded')"
                    "rtf" -> "convertRtf('$encoded')"
                    "sheet", "xlsx", "xls", "ods", "csv", "tsv" ->
                        "convertSheet('$encoded','$kind',$landscape," +
                            "${meta.leftMm},${meta.rightMm},${meta.topMm},${meta.bottomMm}," +
                            "${meta.scale},${meta.fit},'${meta.orientations}',$onlyIndex)"
                    else -> "convertText('$encoded','$kind')"
                }
                web.evaluateJavascript(call) { }
                poll(web, ui, 0) { htmlError ->
                    if (htmlError != null) {
                        finish(null, htmlError)
                    } else {
                        ui.postDelayed({
                            printToPdf(activity, web, landscape) { file, error ->
                                finish(file, error)
                            }
                        }, 400)
                    }
                }
            }
        }
        web.loadUrl("$ORIGIN/converter.html")
    }

    private fun poll(
        web: WebView,
        ui: Handler,
        tries: Int,
        answer: (String?) -> Unit,
    ) {
        if (tries > 150) {
            answer("Конвертация не ответила")
            return
        }
        web.evaluateJavascript("window.__done") { value ->
            val text = value.trim().trim('"')
            when {
                text == "null" || text.isEmpty() -> ui.postDelayed({ poll(web, ui, tries + 1, answer) }, 200)
                text.startsWith("err:") -> answer(text.removePrefix("err:"))
                else -> answer(null)
            }
        }
    }

    private fun printToPdf(
        activity: Activity,
        web: WebView,
        landscape: Boolean,
        done: (File?, String?) -> Unit,
    ) {
        val file = File(activity.cacheDir, "office-${System.currentTimeMillis()}.pdf")
        val media = if (landscape) {
            PrintAttributes.MediaSize.ISO_A4.asLandscape()
        } else {
            PrintAttributes.MediaSize.ISO_A4
        }
        val attributes = PrintAttributes.Builder()
            .setMediaSize(media)
            .setResolution(PrintAttributes.Resolution("pdf", "pdf", 300, 300))
            // Keep the document's own grays: the capsule dithers once, for the
            // printer. A monochrome PDF is already halftoned and produces moire.
            .setColorMode(PrintAttributes.COLOR_MODE_COLOR)
            .setMinMargins(PrintAttributes.Margins.NO_MARGINS)
            .build()
        val fd = ParcelFileDescriptor.open(
            file,
            ParcelFileDescriptor.MODE_CREATE or
                ParcelFileDescriptor.MODE_READ_WRITE or
                ParcelFileDescriptor.MODE_TRUNCATE,
        )
        val adapter = web.createPrintDocumentAdapter("office")
        adapter.onStart()
        adapter.onLayout(
            null,
            attributes,
            null,
            LocalLayoutCallback(object : LocalLayoutCallback.Listener {
                override fun onFinished(info: PrintDocumentInfo?, changed: Boolean) {
                    adapter.onWrite(
                        arrayOf(PageRange.ALL_PAGES),
                        fd,
                        null,
                        LocalWriteCallback(object : LocalWriteCallback.Listener {
                            override fun onFinished(pages: Array<out PageRange>?) {
                                try {
                                    fd.close()
                                } catch (e: Exception) {
                                    Log.w(TAG, "close: ${e.message}")
                                }
                                adapter.onFinish()
                                done(file, null)
                            }

                            override fun onFailed(error: CharSequence?) {
                                done(null, "PDF не записался: $error")
                            }
                        }),
                    )
                }

                override fun onFailed(error: CharSequence?) {
                    done(null, "Разметка не удалась: $error")
                }
            }),
            Bundle(),
        )
    }

    /** Page count and the preview of the chosen page (0 = the first). */
    fun preview(file: File, pageNumber: Int = 0): Pair<Int, Bitmap?> {
        var count = 0
        var bitmap: Bitmap? = null
        try {
            val pfd = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
            val renderer = PdfRenderer(pfd)
            count = renderer.pageCount
            if (count > 0) {
                val page = renderer.openPage(pageNumber.coerceIn(0, count - 1))
                val scale = 1000f / page.width
                val w = (page.width * scale).toInt().coerceAtLeast(1)
                val h = (page.height * scale).toInt().coerceAtLeast(1)
                val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
                bmp.eraseColor(Color.WHITE)
                page.render(bmp, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                page.close()
                bitmap = bmp
            }
            renderer.close()
            pfd.close()
        } catch (e: Exception) {
            Log.w(TAG, "preview: ${e.message}")
        }
        return count to bitmap
    }
}
