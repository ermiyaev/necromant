package ru.necromant.print

import android.app.Activity
import android.app.Dialog
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.pdf.PdfDocument
import android.graphics.pdf.PdfRenderer
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.RadioGroup
import android.widget.SeekBar
import android.widget.TextView
import android.widget.Toast
import java.io.ByteArrayOutputStream

/**
 * The screen between «выбрать файл» and paper: the sheet as it will print, with
 * page range, copies, orientation and quality. A picture can be dragged, scaled
 * and turned right here, and the same picture is composed into the PDF that is
 * sent, so the paper matches the preview.
 */
class PrintActivity : Activity() {
    private data class Item(val uri: Uri, val name: String, val mime: String) {
        val isPdf: Boolean
            get() = mime == "application/pdf" || name.endsWith(".pdf", true)
        val isImage: Boolean
            get() = mime.startsWith("image/")
        val isOffice: Boolean
            get() = Office.isOffice(mime, name)
        var converted: java.io.File? = null
    }

    private lateinit var items: List<Item>
    private lateinit var name: String
    private var isPdf = false
    private var pageCount = 1
    private var ready = false
    private var copies = 1

    private lateinit var preview: SheetPreviewView
    private lateinit var scaleBar: SeekBar
    private lateinit var sheets: MutableList<SheetState>
    private var counts = IntArray(1) { 1 }
    private var current = 0
    private val sheet: SheetState get() = sheets[current]
    private var fullView: SheetPreviewView? = null
    private var syncing = false

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_print)

        val uris = intent.getParcelableArrayListExtra<Uri>("uris")
            ?: listOfNotNull(intent.data)
        if (uris.isEmpty()) {
            finish()
            return
        }
        items = uris.map { Item(it, displayName(it), contentResolver.getType(it) ?: "") }
        counts = IntArray(items.size) { 1 }
        name = items.first().name
        isPdf = items.first().isPdf

        findViewById<TextView>(R.id.back).setOnClickListener { finish() }
        findViewById<TextView>(R.id.fileName).text =
            if (items.size > 1) "$name и ещё ${items.size - 1}" else name
        findViewById<TextView>(R.id.pageCountText).text = getString(R.string.print_preparing)

        preview = findViewById(R.id.preview)
        sheets = items.map {
            SheetState().apply {
                changed = {
                    preview.invalidate()
                    fullView?.invalidate()
                    syncScale()
                }
            }
        }.toMutableList()
        preview.state = sheet
        preview.interactive = !isPdf
        preview.onTap = { openFullPreview() }

        scaleBar = findViewById(R.id.scaleBar)
        scaleBar.setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onProgressChanged(bar: SeekBar?, progress: Int, fromUser: Boolean) {
                if (!fromUser) return
                sheet.scale = progress / 50f
                sheet.touch()
            }

            override fun onStartTrackingTouch(bar: SeekBar?) = Unit
            override fun onStopTrackingTouch(bar: SeekBar?) = Unit
        })

        findViewById<TextView>(R.id.rotate).setOnClickListener {
            sheet.rotation = (sheet.rotation + 90) % 360
            sheet.touch()
        }
        findViewById<ImageView>(R.id.reset).setOnClickListener { sheet.reset() }
        findViewById<TextView>(R.id.prevItem).setOnClickListener {
            if (current > 0) showItem(current - 1)
        }
        findViewById<TextView>(R.id.nextItem).setOnClickListener {
            if (current < items.lastIndex) showItem(current + 1)
        }
        findViewById<View>(R.id.navRow).visibility =
            if (items.size > 1) View.VISIBLE else View.GONE

        val copiesValue = findViewById<TextView>(R.id.copiesValue)
        findViewById<TextView>(R.id.minus).setOnClickListener {
            copies = (copies - 1).coerceAtLeast(1)
            copiesValue.text = copies.toString()
        }
        findViewById<TextView>(R.id.plus).setOnClickListener {
            copies = (copies + 1).coerceAtMost(99)
            copiesValue.text = copies.toString()
        }

        if (!isPdf || items.size > 1) {
            // Page ranges belong to one PDF; with a queue every page is printed.
            findViewById<View>(R.id.pagesLabel).visibility = View.GONE
            findViewById<View>(R.id.pages).visibility = View.GONE
            findViewById<View>(R.id.pagesExample).visibility = View.GONE
        }
        if (items.none { it.isImage }) {
            findViewById<View>(R.id.scaleRow).visibility = View.GONE
        }

        val orientation = findViewById<RadioGroup>(R.id.orientationGroup)
        orientation.check(R.id.orientationFile)
        orientation.setOnCheckedChangeListener { _, id ->
            val landscape = id == R.id.orientationLandscape
            for (state in sheets) {
                state.landscape = landscape
                if (items[current].isPdf) {
                    // The computer turns a portrait page for a landscape sheet.
                    state.rotation = if (landscape) 90 else 0
                }
                state.touch()
            }
        }

        val quality = findViewById<RadioGroup>(R.id.qualityGroup)
        when (Prefs.quality(this)) {
            "draft" -> quality.check(R.id.qualityDraft)
            "text" -> quality.check(R.id.qualityText)
            else -> quality.check(R.id.qualityPhoto)
        }

        findViewById<Button>(R.id.printNow).setOnClickListener { send() }
        showItem(0)
    }

    /** The name the file has in its own folder, not the content:// id. */
    private fun displayName(uri: Uri): String {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
            ?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val index = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (index >= 0) {
                        val value = cursor.getString(index)
                        if (!value.isNullOrBlank()) return value
                    }
                }
            }
        return uri.lastPathSegment ?: "Документ"
    }

    private fun raw(uri: Uri): ByteArray? = try {
        contentResolver.openInputStream(uri)?.use { it.readBytes() }
    } catch (e: Exception) {
        null
    }

    /** Show one file of the queue: its own sheet, its own picture and count. */
    private fun showItem(index: Int) {
        current = index.coerceIn(0, items.lastIndex)
        val item = items[current]
        isPdf = item.isPdf
        preview.state = sheet
        preview.interactive = !isPdf
        preview.invalidate()
        fullView?.state = sheet
        fullView?.invalidate()
        findViewById<TextView>(R.id.fileName).text =
            if (items.size > 1) "${item.name}  (${current + 1} из ${items.size})" else item.name
        findViewById<TextView>(R.id.itemIndex).text = "${current + 1} / ${items.size}"
        if (item.isOffice) {
            // A document prints cleanest without halftone; set it before the
            // preview is ready, so nobody prints the first sheet in Photo mode.
            val quality = findViewById<RadioGroup>(R.id.qualityGroup)
            quality.check(R.id.qualityText)
            Prefs.setQuality(this, "text")
        }
        syncScale()
        ready = false
        if (sheet.bitmap != null) {
            pageCount = counts[current]
            showCount(pageCount)
            ready = true
        } else {
            loadItem(current)
        }
    }

    private fun showCount(count: Int) {
        findViewById<TextView>(R.id.pageCountText).text =
            getString(R.string.print_pages_count, count) +
                if (items.size > 1) " · файлов: ${items.size}" else ""
    }

    /** An office file becomes a PDF right here, then behaves like any PDF. */
    private fun convertItem(index: Int) {
        val item = items[index]
        findViewById<TextView>(R.id.pageCountText).text =
            "Конвертирую ${item.name}…"
        Office.convert(this, item.uri, item.name) { file, error ->
            if (file == null) {
                if (index == current) {
                    findViewById<TextView>(R.id.pageCountText).text =
                        error ?: "Не удалось конвертировать"
                }
                return@convert
            }
            item.converted = file
            Thread {
                val (count, picture) = Office.preview(file)
                runOnUiThread {
                    sheets[index].bitmap = picture
                    counts[index] = count.coerceAtLeast(1)
                    if (index != current) return@runOnUiThread
                    isPdf = true
                    preview.interactive = false
                    // The sheet follows the document's own page, not the last choice.
                    val portrait = picture == null || picture.width <= picture.height
                    val group = findViewById<RadioGroup>(R.id.orientationGroup)
                    group.check(if (portrait) R.id.orientationPortrait else R.id.orientationLandscape)
                    pageCount = counts[index]
                    showCount(pageCount)
                    ready = true
                    preview.invalidate()
                    fullView?.invalidate()
                }
            }.start()
        }
    }

    /** The picture for one file, or the first page of its PDF, plus its page count. */
    private fun loadItem(index: Int) {
        val item = items[index]
        if (item.isOffice) {
            convertItem(index)
            return
        }
        Thread {
            var picture: Bitmap? = null
            var count = 1
            var error: String? = null
            try {
                if (item.isPdf) {
                    contentResolver.openFileDescriptor(item.uri, "r")?.use { pfd ->
                        val renderer = PdfRenderer(pfd)
                        try {
                            count = renderer.pageCount.coerceAtLeast(1)
                            val page = renderer.openPage(0)
                            try {
                                val scale = 1000f / page.width
                                val w = (page.width * scale).toInt().coerceAtLeast(1)
                                val h = (page.height * scale).toInt().coerceAtLeast(1)
                                val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
                                bmp.eraseColor(Color.WHITE)
                                page.render(bmp, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                                picture = bmp
                            } finally {
                                page.close()
                            }
                        } finally {
                            renderer.close()
                        }
                    }
                } else {
                    val bytes = raw(item.uri)
                    if (bytes == null) {
                        error = getString(R.string.print_no_size)
                    } else {
                        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
                        var sample = 1
                        while (bounds.outWidth / sample > 1600 || bounds.outHeight / sample > 1600) {
                            sample *= 2
                        }
                        val decode = BitmapFactory.Options().apply { inSampleSize = sample }
                        picture = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, decode)
                        if (picture == null) error = getString(R.string.print_no_size)
                    }
                }
            } catch (e: Exception) {
                error = e.message ?: getString(R.string.print_no_size)
            }

            runOnUiThread {
                counts[index] = count
                if (picture != null) sheets[index].bitmap = picture
                if (index != current) return@runOnUiThread
                if (picture != null) {
                    preview.invalidate()
                    fullView?.invalidate()
                }
                pageCount = count
                showCount(count)
                ready = true
                if (error != null) {
                    findViewById<TextView>(R.id.pageCountText).text = error
                }
            }
        }.start()
    }

    private fun syncScale() {
        if (syncing) return
        syncing = true
        scaleBar.progress = (sheet.scale * 50f).toInt().coerceIn(0, 100)
        syncing = false
    }

    private fun openFullPreview() {
        val dialog = Dialog(this, android.R.style.Theme_Black_NoTitleBar_Fullscreen)
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.BLACK)
        }
        val view = SheetPreviewView(this).apply {
            state = sheet
            interactive = !items[current].isPdf
        }
        root.addView(view, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f,
        ))

        // Queue navigation and a reset stay in the full-screen view too.
        val nav = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(30, 4, 30, 0)
        }
        val accent = accentColor()
        fun pill(text: String, size: Float): TextView = TextView(this).apply {
            this.text = text
            textSize = size
            gravity = Gravity.CENTER
            setTextColor(accent)
            setBackgroundResource(R.drawable.pill_outline)
            isClickable = true
            val params = LinearLayout.LayoutParams(dp(44), dp(44))
            layoutParams = params
        }
        val prev = pill("‹", 22f)
        val next = pill("›", 22f)
        val index = TextView(this).apply {
            text = "${current + 1} / ${items.size}"
            textSize = 14f
            gravity = Gravity.CENTER
            setTextColor(Color.WHITE)
        }
        val reset = ImageView(this).apply {
            setImageResource(R.drawable.ic_reset)
            setColorFilter(accent)
            setBackgroundResource(R.drawable.pill_outline)
            setPadding(dp(12), dp(12), dp(12), dp(12))
            layoutParams = LinearLayout.LayoutParams(dp(44), dp(44))
            isClickable = true
            setOnClickListener { sheet.reset() }
        }
        nav.addView(prev)
        nav.addView(index, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        nav.addView(next)
        nav.addView(reset, LinearLayout.LayoutParams(dp(44), dp(44)).apply { marginStart = dp(10) })
        val single = items.size <= 1
        prev.visibility = if (single) View.GONE else View.VISIBLE
        next.visibility = if (single) View.GONE else View.VISIBLE
        index.visibility = if (single) View.GONE else View.VISIBLE
        prev.setOnClickListener {
            if (current > 0) {
                showItem(current - 1)
                view.state = sheet
                view.interactive = !items[current].isPdf
                view.invalidate()
                index.text = "${current + 1} / ${items.size}"
            }
        }
        next.setOnClickListener {
            if (current < items.lastIndex) {
                showItem(current + 1)
                view.state = sheet
                view.interactive = !items[current].isPdf
                view.invalidate()
                index.text = "${current + 1} / ${items.size}"
            }
        }
        root.addView(nav)

        val hint = TextView(this).apply {
            text = getString(R.string.print_fullscreen_hint)
            setTextColor(Color.parseColor("#B8C8BE"))
            textSize = 12.5f
            gravity = Gravity.CENTER
            setPadding(0, 10, 0, 4)
        }
        root.addView(hint)
        val done = TextView(this).apply {
            text = getString(R.string.print_fullscreen_done)
            setTextColor(Color.WHITE)
            textSize = 16f
            gravity = Gravity.CENTER
            setBackgroundResource(R.drawable.pill_accent)
            isClickable = true
            setPadding(0, 26, 0, 26)
            setOnClickListener { dialog.dismiss() }
        }
        val params = LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        )
        params.setMargins(40, 10, 40, 34)
        root.addView(done, params)
        fullView = view
        dialog.setOnDismissListener { fullView = null }
        dialog.setContentView(root)
        dialog.show()
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    private fun accentColor(): Int {
        val values = obtainStyledAttributes(intArrayOf(android.R.attr.colorAccent))
        return try {
            values.getColor(0, Color.parseColor("#57D08D"))
        } finally {
            values.recycle()
        }
    }

    /** `1-3, 5` → ranges; an empty field means every page. */
    private fun ranges(): List<IntRange>? {
        if (!isPdf || items.size > 1) return emptyList()
        val text = findViewById<EditText>(R.id.pages).text.toString().trim()
        if (text.isEmpty()) return emptyList()
        val out = mutableListOf<IntRange>()
        for (part in text.split(',')) {
            val piece = part.trim()
            if (piece.isEmpty()) continue
            val dash = piece.indexOf('-')
            val from: Int
            val to: Int
            if (dash > 0) {
                from = piece.substring(0, dash).trim().toIntOrNull() ?: return null
                to = piece.substring(dash + 1).trim().toIntOrNull() ?: return null
            } else {
                from = piece.toIntOrNull() ?: return null
                to = from
            }
            if (from < 1 || to < from) return null
            out.add(from..to)
        }
        return out
    }

    private fun send() {
        if (!ready) {
            toast(getString(R.string.print_preparing))
            return
        }
        val pages = ranges()
        if (pages == null) {
            toast(getString(R.string.print_range_bad))
            return
        }
        if (pages.any { it.last > pageCount }) {
            toast(getString(R.string.print_range_out, pageCount))
            return
        }
        val host = Prefs.host(this)
        if (host.isBlank()) {
            toast("Сначала укажите адрес компьютера в настройках")
            return
        }

        val quality = when (findViewById<RadioGroup>(R.id.qualityGroup).checkedRadioButtonId) {
            R.id.qualityDraft -> "draft"
            R.id.qualityText -> "text"
            else -> "photo"
        }
        Prefs.setQuality(this, quality)
        val options = Ipp.Options(
            copies = copies,
            pages = pages,
            landscape = sheet.landscape,
            quality = quality,
        )

        val result = findViewById<TextView>(R.id.result)
        result.text = getString(R.string.print_sending)
        findViewById<Button>(R.id.printNow).isEnabled = false

        Thread {
            var sent = 0
            var failure: String? = null
            for ((index, item) in items.withIndex()) {
                try {
                    val pdf = when {
                        item.isOffice -> item.converted?.readBytes()
                            ?: throw IllegalStateException("файл не сконвертирован")
                        item.isPdf -> raw(item.uri)
                            ?: throw IllegalStateException("файл не читается")
                        item.isImage -> composeSheet(index)
                        else -> throw IllegalStateException("этот формат пока не печатается")
                    }
                    val perItem = options.copy(
                        pages = if (items.size == 1 && (item.isPdf || item.isOffice)) pages else emptyList(),
                    )
                    val answer = Ipp.send(host, Prefs.port(this), pdf, item.name, perItem)
                    if (answer != null) {
                        failure = "${item.name}: $answer"
                        break
                    }
                    sent++
                } catch (e: Exception) {
                    failure = "${item.name}: ${e.message ?: "ошибка"}"
                    break
                }
            }
            val answer = failure ?: when {
                sent > 1 -> "Отправлено файлов: $sent"
                sent == 1 -> "Отправлено"
                else -> "Ничего не отправлено"
            }
            Prefs.setLastResult(this, answer)
            runOnUiThread {
                result.text = answer
                toast(answer)
                findViewById<Button>(R.id.printNow).isEnabled = true
            }
        }.start()
    }

    /** A photo at a size that keeps it sharp at 300 dpi without eating memory. */
    private fun decode(uri: Uri): Bitmap {
        val bytes = raw(uri) ?: throw IllegalStateException("файл не читается")
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (bounds.outWidth / sample > 2400 || bounds.outHeight / sample > 2400) {
            sample *= 2
        }
        val decode = BitmapFactory.Options().apply { inSampleSize = sample }
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, decode)
            ?: throw IllegalStateException("картинка не читается")
    }

    /** The sheet exactly as the preview shows it, on an A4 PDF page at 300 dpi. */
    private fun composeSheet(index: Int): ByteArray {
        val state = sheets[index]
        val bitmap = state.bitmap ?: decode(items[index].uri)
        val landscape = state.landscape
        val pageW = if (landscape) 842 else 595
        val pageH = if (landscape) 595 else 842
        val px = if (landscape) 3508 else 2480
        val py = if (landscape) 2480 else 3508

        // The layout settings are shared; only the picture changes per file.
        val placed = SheetState().apply {
            this.bitmap = bitmap
            this.landscape = landscape
            scale = state.scale
            dx = state.dx
            dy = state.dy
            rotation = state.rotation
            gray = true
        }

        val paper = Bitmap.createBitmap(px, py, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(paper)
        canvas.drawColor(Color.WHITE)
        SheetRenderer.draw(canvas, RectF(0f, 0f, px.toFloat(), py.toFloat()), placed)

        val document = PdfDocument()
        val page = document.startPage(PdfDocument.PageInfo.Builder(pageW, pageH, 1).create())
        page.canvas.drawBitmap(
            paper,
            null,
            RectF(0f, 0f, pageW.toFloat(), pageH.toFloat()),
            Paint(Paint.FILTER_BITMAP_FLAG),
        )
        document.finishPage(page)
        val out = ByteArrayOutputStream()
        document.writeTo(out)
        document.close()
        paper.recycle()
        return out.toByteArray()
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
