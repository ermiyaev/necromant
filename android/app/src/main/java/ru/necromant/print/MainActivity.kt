package ru.necromant.print

import android.app.Activity
import android.content.Intent
import android.content.res.Configuration
import android.graphics.BitmapFactory
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.pdf.PdfDocument
import android.net.Uri
import android.os.Bundle
import android.print.PrintManager
import android.provider.Settings
import android.widget.Button
import android.widget.RadioGroup
import android.widget.TextView
import android.widget.Toast
import java.io.ByteArrayOutputStream

/**
 * The first screen: whether printing is ready, the quality of the next sheet and
 * two actions — choose a file or print a test page. Everything that is set once
 * lives in the settings screen.
 */
class MainActivity : Activity() {
    private val openFile = 42
    private val openPhoto = 43

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        val serviceBanner = findViewById<android.view.View>(R.id.serviceBanner)
        serviceBanner.visibility = if (printServiceEnabled()) android.view.View.GONE else android.view.View.VISIBLE

        findViewById<Button>(R.id.enableService).setOnClickListener {
            startActivity(Intent(Settings.ACTION_PRINT_SETTINGS))
        }

        findViewById<Button>(R.id.openSettings).setOnClickListener {
            startActivity(Intent(this, SettingsActivity::class.java))
        }

        val quality = findViewById<RadioGroup>(R.id.qualityGroup)
        when (Prefs.quality(this)) {
            "draft" -> quality.check(R.id.qualityDraft)
            "text" -> quality.check(R.id.qualityText)
            else -> quality.check(R.id.qualityPhoto)
        }
        quality.setOnCheckedChangeListener { _, id ->
            Prefs.setQuality(
                this,
                when (id) {
                    R.id.qualityDraft -> "draft"
                    R.id.qualityText -> "text"
                    else -> "photo"
                },
            )
        }

        findViewById<Button>(R.id.pickFile).setOnClickListener {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "*/*"
                putExtra(
                    Intent.EXTRA_MIME_TYPES,
                    arrayOf("application/pdf", "image/*"),
                )
            }
            startActivityForResult(intent, openFile)
        }

        // Two ways in, because people think "document" and "picture" separately:
        // one opens the file manager, the other the gallery.
        findViewById<Button>(R.id.pickPhoto).setOnClickListener {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "image/*"
            }
            startActivityForResult(intent, openPhoto)
        }

        findViewById<TextView>(R.id.lastResult).text = Prefs.lastResult(this)
        handleShared(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleShared(intent)
    }

    /** Only true when our service is among the ones the system has enabled. */
    private fun printServiceEnabled(): Boolean {
        val manager = getSystemService(PrintManager::class.java) ?: return false
        return manager.isPrintServiceEnabled(
            android.content.ComponentName(this, NecromantPrintService::class.java),
        )
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (resultCode != RESULT_OK) return
        if (requestCode != openFile && requestCode != openPhoto) return
        val uri: Uri = data?.data ?: return
        val mime = contentResolver.getType(uri) ?: ""
        send("Выбранный файл", mime, uri)
    }

    /**
     * «Поделиться → Necromant»: a picture or a PDF from any app. A picture is
     * wrapped into a one-page A4 PDF, because the computer prints PDF.
     */
    private fun handleShared(intent: Intent?) {
        if (intent?.action != Intent.ACTION_SEND) return
        val uri = intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM) ?: return
        send("Изображение", intent.type ?: "", uri)
    }

    private fun send(name: String, mime: String, uri: Uri) {
        val host = Prefs.host(this)
        if (host.isBlank()) {
            toast("Сначала укажите адрес компьютера в настройках")
            return
        }
        toast("Отправляю на печать…")
        Thread {
            val answer: String = try {
                val raw = contentResolver.openInputStream(uri)?.use { it.readBytes() }
                if (raw == null) {
                    "Файл не читается"
                } else {
                    val pdf = if (mime.startsWith("image/")) imageToPdf(raw) else raw
                    Ipp.send(host, Prefs.port(this), pdf, name) ?: "Отправлено"
                }
            } catch (e: Exception) {
                e.message ?: "Ошибка"
            }
            Prefs.setLastResult(this, answer)
            runOnUiThread {
                toast(answer)
                findViewById<TextView>(R.id.lastResult).text = answer
            }
        }.start()
    }

    /** One page, sent straight to the computer: the shortest end-to-end check. */
    private fun sendTestPage() {
        val host = Prefs.host(this)
        if (host.isBlank()) {
            toast("Сначала укажите адрес компьютера в настройках")
            return
        }
        val pdf = simplePdf()
        toast("Отправляю пробную страницу…")
        Thread {
            val answer = Ipp.send(host, Prefs.port(this), pdf, "Пробная страница") ?: "Отправлено"
            Prefs.setLastResult(this, answer)
            runOnUiThread {
                toast(answer)
                findViewById<TextView>(R.id.lastResult).text = answer
            }
        }.start()
    }

    private fun simplePdf(): ByteArray {
        val document = PdfDocument()
        val page = document.startPage(PdfDocument.PageInfo.Builder(595, 842, 1).create())
        val paint = Paint().apply { isAntiAlias = true; textSize = 26f }
        page.canvas.drawText("Necromant", 60f, 110f, paint)
        paint.textSize = 15f
        page.canvas.drawText("Печать с телефона работает.", 60f, 150f, paint)
        page.canvas.drawText("Найдено и отправлено приложением Necromant.", 60f, 180f, paint)
        document.finishPage(page)
        val out = ByteArrayOutputStream()
        document.writeTo(out)
        document.close()
        return out.toByteArray()
    }

    private fun imageToPdf(raw: ByteArray): ByteArray {
        val bitmap = BitmapFactory.decodeByteArray(raw, 0, raw.size)
            ?: throw IllegalStateException("картинка не читается")
        val width = 595
        val height = 842
        val document = PdfDocument()
        val page = document.startPage(PdfDocument.PageInfo.Builder(width, height, 1).create())
        val scale = minOf(width.toFloat() / bitmap.width, height.toFloat() / bitmap.height)
        val drawnW = bitmap.width * scale
        val drawnH = bitmap.height * scale
        val left = (width - drawnW) / 2f
        val top = (height - drawnH) / 2f
        page.canvas.drawBitmap(
            bitmap, null,
            RectF(left, top, left + drawnW, top + drawnH),
            Paint(Paint.FILTER_BITMAP_FLAG),
        )
        document.finishPage(page)
        val out = ByteArrayOutputStream()
        document.writeTo(out)
        document.close()
        return out.toByteArray()
    }

    override fun onResume() {
        super.onResume()
        val banner = findViewById<android.view.View>(R.id.serviceBanner)
        banner.visibility = if (printServiceEnabled()) android.view.View.GONE else android.view.View.VISIBLE
        findViewById<TextView>(R.id.lastResult).text = Prefs.lastResult(this)
    }

    private fun applyTheme() {
        val dark = when (Prefs.theme(this)) {
            1 -> true
            2 -> false
            else -> (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
                Configuration.UI_MODE_NIGHT_YES
        }
        setTheme(if (dark) R.style.AppTheme_Dark else R.style.AppTheme)
    }

    private fun toast(text: String) {
        Toast.makeText(this, text, Toast.LENGTH_SHORT).show()
    }
}
