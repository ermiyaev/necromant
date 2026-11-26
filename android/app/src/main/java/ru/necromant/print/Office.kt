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
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import java.io.File

/**
 * Office documents become PDF on the phone: mammoth turns DOCX into clean HTML
 * inside an off-screen WebView, and Android's own print adapter writes the PDF.
 * No computer, no internet, no cloud service.
 */
object Office {
    private const val TAG = "Office"

    fun isOffice(mime: String, name: String): Boolean {
        val lower = name.lowercase()
        return mime.startsWith("application/vnd.openxmlformats-officedocument.wordprocessingml") ||
            mime.startsWith("application/vnd.openxmlformats-officedocument.spreadsheetml") ||
            mime == "application/msword" ||
            mime == "application/vnd.ms-excel" ||
            mime == "application/rtf" ||
            lower.endsWith(".docx") ||
            lower.endsWith(".doc") ||
            lower.endsWith(".rtf") ||
            lower.endsWith(".xlsx") ||
            lower.endsWith(".xls")
    }

    /** Convert `uri` into an A4 PDF in the cache folder. Callback comes on the UI thread. */
    fun convert(activity: Activity, uri: Uri, name: String, done: (File?, String?) -> Unit) {
        val lower = name.lowercase()
        val kind = when {
            lower.endsWith(".docx") -> "docx"
            lower.endsWith(".xlsx") || lower.endsWith(".xls") -> "xlsx"
            else -> {
                done(
                    null,
                    "Пока конвертирую DOCX и XLSX. Старый .doc, .rtf и презентации — следом.",
                )
                return
            }
        }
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
            FrameLayout.LayoutParams((794 * density).toInt(), (1123 * density).toInt()),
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
                val call = if (kind == "xlsx") "convertXlsx" else "convertBase64"
                web.evaluateJavascript("$call('$encoded')") { }
                poll(web, ui, 0) { htmlError ->
                    if (htmlError != null) {
                        finish(null, htmlError)
                    } else {
                        ui.postDelayed({
                            printToPdf(activity, web) { file, error -> finish(file, error) }
                        }, 400)
                    }
                }
            }
        }
        web.loadUrl("file:///android_asset/converter.html")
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

    private fun printToPdf(activity: Activity, web: WebView, done: (File?, String?) -> Unit) {
        val file = File(activity.cacheDir, "office-${System.currentTimeMillis()}.pdf")
        val attributes = PrintAttributes.Builder()
            .setMediaSize(PrintAttributes.MediaSize.ISO_A4)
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

    /** Page count and first-page preview of a converted PDF. */
    fun preview(file: File): Pair<Int, Bitmap?> {
        var count = 0
        var bitmap: Bitmap? = null
        try {
            val pfd = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
            val renderer = PdfRenderer(pfd)
            count = renderer.pageCount
            if (count > 0) {
                val page = renderer.openPage(0)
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
