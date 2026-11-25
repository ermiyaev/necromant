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
import android.widget.ImageView
import android.widget.RadioGroup
import android.widget.TextView
import android.widget.Toast
import java.io.ByteArrayOutputStream

/**
 * The first screen: whether printing is ready, two ways to choose what to print
 * and the quality of the next sheet. Everything that is set once lives in the
 * settings screen.
 */
class MainActivity : Activity() {
    private val openFile = 42
    private val openPhoto = 43

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        findViewById<ImageView>(R.id.wordmark).setImageResource(
            if (darkTheme()) R.drawable.wordmark_dark else R.drawable.wordmark_light,
        )

        val serviceBanner = findViewById<android.view.View>(R.id.serviceBanner)
        serviceBanner.visibility = if (printServiceEnabled()) android.view.View.GONE else android.view.View.VISIBLE

        findViewById<Button>(R.id.enableService).setOnClickListener {
            startActivity(Intent(Settings.ACTION_PRINT_SETTINGS))
        }

        findViewById<TextView>(R.id.openSettings).setOnClickListener {
            startActivity(Intent(this, SettingsActivity::class.java))
        }

        findViewById<TextView>(R.id.openHelp).setOnClickListener {
            startActivity(Intent(this, HelpActivity::class.java))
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

        findViewById<android.view.View>(R.id.pickFile).setOnClickListener {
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
        findViewById<android.view.View>(R.id.pickPhoto).setOnClickListener {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "image/*"
            }
            startActivityForResult(intent, openPhoto)
        }

        showLast()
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
                showLast()
            }
        }.start()
    }

    /** A picture becomes one A4 page, because the computer prints PDF. */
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
        showLast()
    }

    /** The «last print» card stays out of the way until something was printed. */
    private fun showLast() {
        val text = Prefs.lastResult(this)
        findViewById<TextView>(R.id.lastResult).text = text
        findViewById<android.view.View>(R.id.lastCard).visibility =
            if (text.isBlank()) android.view.View.GONE else android.view.View.VISIBLE
    }

    private fun applyTheme() {
        setTheme(if (darkTheme()) R.style.AppTheme_Dark else R.style.AppTheme)
    }

    private fun darkTheme(): Boolean = when (Prefs.theme(this)) {
        1 -> true
        2 -> false
        else -> (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
            Configuration.UI_MODE_NIGHT_YES
    }

    private fun toast(text: String) {
        Toast.makeText(this, text, Toast.LENGTH_SHORT).show()
    }
}
