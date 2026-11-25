package com.example.officeproto

import android.app.Activity
import android.graphics.Bitmap
import android.graphics.pdf.PdfRenderer
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.print.LocalLayoutCallback
import android.print.LocalWriteCallback
import android.print.PageRange
import android.print.PrintAttributes
import android.print.PrintDocumentAdapter
import android.print.PrintDocumentInfo
import android.util.Base64
import android.util.Log
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.ImageView
import android.widget.TextView
import java.io.File

/**
 * A real DOCX → PDF test: mammoth turns the document into HTML inside a WebView,
 * and the WebView's own print adapter writes the PDF. Nothing is drawn by hand.
 */
class MainActivity : Activity() {
    companion object {
        private const val TAG = "OfficeProto"
        private const val PDF_NAME = "test.pdf"
    }

    private lateinit var web: WebView
    private lateinit var status: TextView
    private lateinit var preview: ImageView
    private val ui = Handler(Looper.getMainLooper())
    private var converting = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        status = findViewById(R.id.txt_status)
        preview = findViewById(R.id.img_preview)
        web = findViewById<WebView>(R.id.webview).apply {
            settings.javaScriptEnabled = true
            settings.allowFileAccess = true
            settings.domStorageEnabled = true
            // Lay the page out like A4 at 96 dpi, so the print adapter fills the sheet.
            val density = resources.displayMetrics.density
            layoutParams = android.widget.FrameLayout.LayoutParams(
                (794 * density).toInt(),
                (1123 * density).toInt(),
            )
            webViewClient = object : WebViewClient() {
                override fun onPageFinished(view: WebView?, url: String?) {
                    convert()
                }
            }
        }
        findViewById<Button>(R.id.btn_test_docx).setOnClickListener { start() }
        start()
    }

    private fun start() {
        if (converting) return
        converting = true
        status.text = "Загружаю mammoth…"
        web.loadUrl("file:///android_asset/converter.html")
    }

    private fun convert() {
        status.text = "Читаю DOCX…"
        val bytes = assets.open("sample.docx").use { it.readBytes() }
        val b64 = Base64.encodeToString(bytes, Base64.NO_WRAP)
        web.evaluateJavascript("convertBase64('$b64')") { }
        waitForHtml(0)
    }

    /** mammoth works through a Promise, so poll the flag the page sets. */
    private fun waitForHtml(tries: Int) {
        if (tries > 150) {
            status.text = "Ошибка: конвертация не ответила"
            converting = false
            return
        }
        web.evaluateJavascript("window.__done") { value ->
            val text = value.trim().trim('"')
            when {
                text == "null" || text.isEmpty() -> ui.postDelayed({ waitForHtml(tries + 1) }, 200)
                text.startsWith("err:") -> {
                    status.text = "Ошибка DOCX: ${text.removePrefix("err:")}"
                    converting = false
                }
                else -> {
                    status.text = "HTML готов, печатаю PDF…"
                    ui.postDelayed({ printToPdf() }, 400)
                }
            }
        }
    }

    private fun printToPdf() {
        Log.d(TAG, "web ${web.width}x${web.height} density ${resources.displayMetrics.density}")
        val file = File(filesDir, PDF_NAME)
        val attributes = PrintAttributes.Builder()
            .setMediaSize(PrintAttributes.MediaSize.ISO_A4)
            .setResolution(PrintAttributes.Resolution("pdf", "pdf", 300, 300))
            .setColorMode(PrintAttributes.COLOR_MODE_MONOCHROME)
            .setMinMargins(PrintAttributes.Margins.NO_MARGINS)
            .build()
        val fd = ParcelFileDescriptor.open(
            file,
            ParcelFileDescriptor.MODE_CREATE or
                ParcelFileDescriptor.MODE_READ_WRITE or
                ParcelFileDescriptor.MODE_TRUNCATE,
        )
        val adapter = web.createPrintDocumentAdapter("docx")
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
                                converting = false
                                showPdf(file)
                            }

                            override fun onFailed(error: CharSequence?) {
                                status.text = "Ошибка записи PDF: $error"
                                converting = false
                            }
                        }),
                    )
                }

                override fun onFailed(error: CharSequence?) {
                    status.text = "Ошибка разметки: $error"
                    converting = false
                }
            }),
            Bundle(),
        )
    }

    private fun showPdf(file: File) {
        try {
            val size = file.length()
            val pfd = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
            val renderer = PdfRenderer(pfd)
            val pages = renderer.pageCount
            status.text = "PDF: ${size / 1024} KB, страниц: $pages"
            Log.d(TAG, "PDF ${file.absolutePath} size=$size pages=$pages")
            if (pages > 0) {
                val page = renderer.openPage(0)
                val bitmap = Bitmap.createBitmap(page.width, page.height, Bitmap.Config.ARGB_8888)
                bitmap.eraseColor(android.graphics.Color.WHITE)
                page.render(bitmap, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                preview.setImageBitmap(bitmap)
                page.close()
            }
            renderer.close()
            pfd.close()
        } catch (e: Exception) {
            status.text = "PDF создан, но не читается: ${e.message}"
        }
    }
}
