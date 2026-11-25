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
import android.provider.Settings
import android.widget.Button
import android.widget.EditText
import android.widget.RadioGroup
import android.widget.TextView
import android.widget.Toast
import java.io.ByteArrayOutputStream

/**
 * A small settings window: the theme, the address of the computer, and a scan of
 * the local network. The printing itself lives in the system print dialog.
 */
class MainActivity : Activity() {
    private var discovery: Discovery? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)
        handleShared(intent)

        val host = findViewById<EditText>(R.id.host)
        val port = findViewById<EditText>(R.id.port)
        val foundList = findViewById<TextView>(R.id.foundList)
        val themeGroup = findViewById<RadioGroup>(R.id.themeGroup)

        host.setText(Prefs.host(this))
        port.setText(Prefs.port(this).toString())

        findViewById<Button>(R.id.openPrintSettings).setOnClickListener {
            startActivity(Intent(Settings.ACTION_PRINT_SETTINGS))
        }

        findViewById<Button>(R.id.testPage).setOnClickListener {
            sendTestPage()
        }

        when (Prefs.theme(this)) {
            1 -> themeGroup.check(R.id.themeDark)
            2 -> themeGroup.check(R.id.themeLight)
            else -> themeGroup.check(R.id.themeSystem)
        }

        themeGroup.setOnCheckedChangeListener { _, checkedId ->
            val mode = when (checkedId) {
                R.id.themeDark -> 1
                R.id.themeLight -> 2
                else -> 0
            }
            Prefs.setTheme(this, mode)
            recreate()
        }

        findViewById<Button>(R.id.save).setOnClickListener {
            Prefs.setHost(this, host.text.toString())
            Prefs.setPort(this, port.text.toString().toIntOrNull() ?: 6310)
            toast(getString(R.string.ok))
        }

        findViewById<Button>(R.id.check).setOnClickListener {
            val h = host.text.toString().trim()
            val p = port.text.toString().toIntOrNull() ?: 6310
            Thread {
                val ok = Ipp.probe(h, p)
                runOnUiThread {
                    toast(getString(if (ok) R.string.ok else R.string.fail))
                }
            }.start()
        }

        findViewById<Button>(R.id.scan).setOnClickListener {
            foundList.text = "…"
            val d = Discovery(this)
            discovery?.stop()
            discovery = d
            val lines = mutableListOf<String>()
            d.start { peer ->
                runOnUiThread {
                    lines.add("${peer.name} · ${peer.host}:${peer.port}")
                    foundList.text = lines.joinToString("\n")
                    host.setText(peer.host)
                    port.setText(peer.port.toString())
                    Prefs.setHost(this, peer.host)
                    Prefs.setPort(this, peer.port)
                }
            }
        }
    }

    override fun onDestroy() {
        discovery?.stop()
        discovery = null
        super.onDestroy()
    }

    /**
     * «Поделиться → Necromant»: a picture or a PDF from any app. A picture is
     * wrapped into a one-page A4 PDF here, because the receiver prints PDF.
     */
    private fun handleShared(intent: Intent?) {
        if (intent?.action != Intent.ACTION_SEND) return
        val uri = intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM) ?: return
        val mime = intent.type ?: ""
        val host = Prefs.host(this)
        if (host.isBlank()) {
            toast("Сначала укажите адрес компьютера")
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
                    Ipp.send(host, Prefs.port(this), pdf, "Изображение") ?: "Отправлено"
                }
            } catch (e: Exception) {
                e.message ?: "Ошибка"
            }
            runOnUiThread { toast(answer) }
        }.start()
    }

    /**
     * One page, sent straight to the computer: the shortest way to see that the
     * whole chain — phone, network, capsule, printer — is alive.
     */
    private fun sendTestPage() {
        val host = Prefs.host(this)
        if (host.isBlank()) {
            toast("Сначала укажите адрес компьютера")
            return
        }
        val pdf = simplePdf()
        toast("Отправляю пробную страницу…")
        Thread {
            val answer = Ipp.send(host, Prefs.port(this), pdf, "Пробная страница")
            runOnUiThread { toast(answer ?: "Страница отправлена") }
        }.start()
    }

    private fun simplePdf(): ByteArray {
        val document = PdfDocument()
        val page = document.startPage(PdfDocument.PageInfo.Builder(595, 842, 1).create())
        val paint = Paint().apply {
            isAntiAlias = true
            textSize = 26f
        }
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
        val scale = minOf(
            width.toFloat() / bitmap.width,
            height.toFloat() / bitmap.height,
        )
        val drawnW = bitmap.width * scale
        val drawnH = bitmap.height * scale
        val left = (width - drawnW) / 2f
        val top = (height - drawnH) / 2f
        page.canvas.drawBitmap(
            bitmap,
            null,
            RectF(left, top, left + drawnW, top + drawnH),
            Paint(Paint.FILTER_BITMAP_FLAG),
        )
        document.finishPage(page)
        val out = ByteArrayOutputStream()
        document.writeTo(out)
        document.close()
        return out.toByteArray()
    }

    private fun applyTheme() {
        val dark = when (Prefs.theme(this)) {
            1 -> true
            2 -> false
            else -> (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
                Configuration.UI_MODE_NIGHT_YES
        }
        setTheme(
            if (dark) R.style.AppTheme_Dark else R.style.AppTheme
        )
    }

    private fun toast(text: String) {
        Toast.makeText(this, text, Toast.LENGTH_SHORT).show()
    }
}
