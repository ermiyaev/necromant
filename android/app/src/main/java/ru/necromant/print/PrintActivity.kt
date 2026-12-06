package ru.necromant.print

import android.animation.Animator
import android.animation.ObjectAnimator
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
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.RadioGroup
import android.widget.SeekBar
import android.widget.TextView
import android.widget.Toast
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream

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
            get() = mime.startsWith("image/") ||
                name.endsWith(".jpg", true) ||
                name.endsWith(".jpeg", true) ||
                name.endsWith(".png", true)
        val isOffice: Boolean
            get() = Office.isOffice(mime, name)
        var converted: java.io.File? = null
        /** The conversion with its per-sheet parts; lets one page change paper. */
        var meta: Office.Converted? = null
        /** Which sheet each printed page came from; -1 when unknown. */
        var pageSheet: IntArray = IntArray(0)
    }

    private lateinit var items: MutableList<Item>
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
    private var pageOf = IntArray(0)
    private var page = 0
    private var unlocked = false
    private var renderToken = 0
    private val sheet: SheetState get() = sheets[current]
    private var fullView: SheetPreviewView? = null
    private var fullCollage: CollageView? = null
    private var fullGridBtn: TextView? = null
    private var fullFreeBtn: TextView? = null
    private var fullSync: (() -> Unit)? = null
    private var syncing = false
    /** A sheet is being laid out again; nothing may be sent meanwhile. */
    private var busy = false
    /** When the job came from the print queue, a good print removes it there. */
    private var queueId: String = ""

    /** Photos of one queue can become a single page instead of one page each. */
    private lateinit var collagePreview: CollageView
    private var collageOn = false
    private var collageBusy = false
    private val askCollageStorage = 73
    private var pendingCollageSave: Boolean? = null

    /** A PDF or a converted office file: its pages are the document's pages. */
    private val documentMode: Boolean
        get() = items.isNotEmpty() && (items[current].isPdf || items[current].isOffice)

    /** Two or more photos can become one page. */
    private fun canCollage(): Boolean = items.size > 1 && items.all { it.isImage }

    override fun attachBaseContext(newBase: android.content.Context) {
        super.attachBaseContext(Lang.wrap(newBase))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_print)

        queueId = intent.getStringExtra("queue_id").orEmpty()
        val uris = intent.getParcelableArrayListExtra<Uri>("uris")
            ?: listOfNotNull(intent.data)
        if (uris.isEmpty()) {
            finish()
            return
        }
        items = uris.map { Item(it, displayName(it), contentResolver.getType(it) ?: "") }
            .toMutableList()
        counts = IntArray(items.size) { 1 }
        pageOf = IntArray(items.size)
        name = items.first().name
        isPdf = items.first().isPdf

        findViewById<TextView>(R.id.back).setOnClickListener { finish() }
        findViewById<TextView>(R.id.fileName).text =
            if (items.size > 1) getString(R.string.print_file_more, name, items.size - 1) else name
        findViewById<TextView>(R.id.pageCountText).text = getString(R.string.print_preparing)

        preview = findViewById(R.id.preview)
        if (resources.configuration.smallestScreenWidthDp >= 600) {
            // A tablet has the room for a page big enough to actually read.
            findViewById<View>(R.id.previewBox).layoutParams =
                findViewById<View>(R.id.previewBox).layoutParams.apply {
                    height = (360 * resources.displayMetrics.density).toInt()
                }
        }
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
        preview.onTap = { openFullPreview() }

        collagePreview = findViewById(R.id.collagePreview)
    collagePreview.onTap = { openFullPreview() }
        findViewById<TextView>(R.id.collageToggle).setOnClickListener { toggleCollage() }
        findViewById<TextView>(R.id.collageGrid).setOnClickListener { setCollageMode(true) }
        findViewById<TextView>(R.id.collageFree).setOnClickListener { setCollageMode(false) }
        findViewById<TextView>(R.id.collageGallery).setOnClickListener { saveCollage(false) }
        findViewById<TextView>(R.id.collagePdf).setOnClickListener { saveCollage(true) }
        findViewById<View>(R.id.collageToggle).visibility =
            if (canCollage()) View.VISIBLE else View.GONE

        findViewById<View>(R.id.prevPage).setOnClickListener { showPage(page - 1) }
        findViewById<View>(R.id.nextPage).setOnClickListener { showPage(page + 1) }
        findViewById<ImageView>(R.id.lock).setOnClickListener {
            setUnlocked(!unlocked)
        }
        findViewById<View>(R.id.pageOrient).setOnClickListener { turnPage() }

        // Contrast for printing: the scan itself stays untouched, only the
        // page that goes to the printer is darkened or lightened. Remembered
        // for every next print.
        val contrastBar = findViewById<SeekBar>(R.id.contrastBar)
        val contrastValue = findViewById<TextView>(R.id.contrastValue)
        contrastBar.progress = Prefs.contrast(this) - 40
        contrastValue.text = "${Prefs.contrast(this)}%"
        contrastBar.setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onProgressChanged(bar: SeekBar?, progress: Int, fromUser: Boolean) {
                val value = 40 + progress
                contrastValue.text = "$value%"
                if (!fromUser) return
                Prefs.setContrast(this@PrintActivity, value)
                sheets.forEach { it.contrast = value }
                refreshContrast(value)
            }

            override fun onStartTrackingTouch(bar: SeekBar?) = Unit
            override fun onStopTrackingTouch(bar: SeekBar?) = Unit
        })
        findViewById<TextView>(R.id.printTest).setOnClickListener { askContrast() }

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

        findViewById<View>(R.id.rotate).setOnClickListener {
            sheet.rotation = (sheet.rotation + 90) % 360
            sheet.touch()
        }
        findViewById<ImageView>(R.id.reset).setOnClickListener { sheet.reset() }
        // Colour is the normal view now; the printer is black and white, so a
        // separate button shows exactly what it will produce.
        val bwButton = findViewById<TextView>(R.id.bwToggle)
        bwButton.setOnClickListener { toggleBw(bwButton) }
        findViewById<View>(R.id.saveGallery).setOnClickListener { savePages(false) }
        findViewById<View>(R.id.savePdf).setOnClickListener { savePages(true) }

        findViewById<View>(R.id.prevItem).setOnClickListener {
            if (current > 0) showItem(current - 1)
        }
        findViewById<View>(R.id.nextItem).setOnClickListener {
            if (current < items.lastIndex) showItem(current + 1)
        }
        findViewById<View>(R.id.navRow).visibility =
            if (items.size > 1) View.VISIBLE else View.GONE

        val copiesValue = findViewById<TextView>(R.id.copiesValue)
        findViewById<View>(R.id.minus).setOnClickListener {
            copies = (copies - 1).coerceAtLeast(1)
            copiesValue.text = copies.toString()
        }
        findViewById<View>(R.id.plus).setOnClickListener {
            copies = (copies + 1).coerceAtMost(99)
            copiesValue.text = copies.toString()
        }

        // Word and Excel become a PDF here: their page numbers appear after
        // conversion, but the range must already be available.
        val paginated = items.size == 1 && (items[0].isPdf || items[0].isOffice)
        if (!paginated) {
            // Page ranges belong to one document; with a queue every page is printed.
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

        findViewById<android.view.View>(R.id.queueSend).setOnClickListener { queueCurrent() }
        findViewById<Button>(R.id.printNow).setOnClickListener { send() }
        showItem(0)
        showCableHint()
    }

    /** The print screen says at once when the printer is on the phone's cable. */
    private fun showCableHint() {
        val device = UsbPrint.attached(this) ?: return
        val allowed = UsbPrint.hasPermission(this, device)
        findViewById<TextView>(R.id.result).text =
            if (allowed) getString(R.string.print_cable_printer, UsbPrint.describe(this, device))
            else getString(R.string.print_cable_need, UsbPrint.describe(this, device))
    }

    override fun onResume() {
        super.onResume()
        showCableHint()
    }

    /** The name the file has in its own folder, not the content:// id. */
    private fun displayName(uri: Uri): String {
        try {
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
        } catch (e: Exception) {
            // A plain file:// URI has no content provider behind it.
        }
        return uri.lastPathSegment ?: getString(R.string.print_document)
    }

    private fun raw(uri: Uri): ByteArray? = try {
        contentResolver.openInputStream(uri)?.use { it.readBytes() }
    } catch (e: Exception) {
        null
    }

    /** Show one file of the queue: its own sheet, its own picture and count. */
    private fun showItem(index: Int) {
        current = index.coerceIn(0, items.lastIndex)
        sheets.forEach { it.contrast = Prefs.contrast(this) }
        val item = items[current]
        isPdf = item.isPdf
        page = pageOf[current]
        unlocked = false
        preview.state = sheet
        preview.invalidate()
        fullView?.state = sheet
        fullView?.invalidate()
        // A document keeps each page's own paper: a landscape page of the PDF
        // must lie on a landscape sheet, not be squeezed into a portrait one.
        val doc = documentMode
        findViewById<View>(R.id.orientationLabel).visibility =
            if (doc) View.GONE else View.VISIBLE
        findViewById<View>(R.id.orientationGroup).visibility =
            if (doc) View.GONE else View.VISIBLE
        applyLock()
        findViewById<TextView>(R.id.fileName).text =
            if (items.size > 1) getString(R.string.print_file_of, item.name, current + 1, items.size) else item.name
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
            updatePageRow()
            ready = true
        } else {
            loadItem(current)
        }
    }

    private fun showCount(count: Int) {
        findViewById<TextView>(R.id.pageCountText).text =
            getString(R.string.print_pages_count, count) +
                if (items.size > 1) getString(R.string.print_files_count, items.size) else ""
    }

    /**
     * A document prints as it is: dragging its layout would only mislead, so
     * gestures are off until the lock says otherwise. Locking again puts the
     * page back where it belongs.
     */
    private fun setUnlocked(value: Boolean) {
        unlocked = value
        if (!value) {
            sheet.scale = 1f
            sheet.dx = 0f
            sheet.dy = 0f
            sheet.touch()
        }
        applyLock()
    }

    private fun applyLock() {
        val free = unlocked
        preview.interactive = !documentMode || free
        fullView?.interactive = !documentMode || free
        val lock = findViewById<ImageView>(R.id.lock)
        lock.setImageResource(if (free) R.drawable.ic_lock_open else R.drawable.ic_lock)
        lock.contentDescription = getString(if (free) R.string.print_lock else R.string.print_unlock)
    }

    /** Page arrows exist only for a document with more than one page. */
    private fun updatePageRow() {
        if (collageOn) {
            findViewById<View>(R.id.pageRow).visibility = View.GONE
            findViewById<View>(R.id.navRow).visibility = View.GONE
            return
        }
        findViewById<View>(R.id.pageRow).visibility =
            if (documentMode) View.VISIBLE else View.GONE
        if (!documentMode) return
        val multi = pageCount > 1
        findViewById<View>(R.id.prevPage).visibility = if (multi) View.VISIBLE else View.GONE
        findViewById<View>(R.id.nextPage).visibility = if (multi) View.VISIBLE else View.GONE
        findViewById<View>(R.id.pageOrient).visibility =
            if (sheetOfPage() >= 0) View.VISIBLE else View.GONE
        val label = findViewById<TextView>(R.id.pageIndex)
        // The label stays even for one page: it keeps the buttons in place.
        label.visibility = View.VISIBLE
        label.text = getString(R.string.print_page_short, page + 1, pageCount)
        findViewById<View>(R.id.prevPage).alpha = if (page > 0) 1f else 0.35f
        findViewById<View>(R.id.nextPage).alpha = if (page < pageCount - 1) 1f else 0.35f
    }

    private fun showPage(target: Int) {
        if (!documentMode || pageCount <= 1) return
        val next = target.coerceIn(0, pageCount - 1)
        if (next == page) return
        page = next
        pageOf[current] = next
        updatePageRow()
        loadPage(current, next)
    }

    /** Renders one page of a PDF or of an already converted document. */
    private fun renderPage(item: Item, wanted: Int): Pair<Int, Bitmap?> {
        if (item.isOffice) {
            val file = item.converted ?: return 1 to null
            return Office.preview(file, wanted)
        }
        contentResolver.openFileDescriptor(item.uri, "r")?.use { pfd ->
            val renderer = PdfRenderer(pfd)
            try {
                val count = renderer.pageCount.coerceAtLeast(1)
                val page = renderer.openPage(wanted.coerceIn(0, count - 1))
                try {
                    val scale = 1000f / page.width
                    val w = (page.width * scale).toInt().coerceAtLeast(1)
                    val h = (page.height * scale).toInt().coerceAtLeast(1)
                    val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
                    bmp.eraseColor(Color.WHITE)
                    page.render(bmp, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                    return count to bmp
                } finally {
                    page.close()
                }
            } finally {
                renderer.close()
            }
        }
        return 1 to null
    }

    /** Turns a page without touching the queue or the print settings. */
    private fun loadPage(index: Int, wanted: Int) {
        val item = items[index]
        if (!item.isPdf && !item.isOffice) return
        val token = ++renderToken
        Thread {
            val picture = try {
                renderPage(item, wanted)
            } catch (e: Exception) {
                null
            }
            runOnUiThread {
                if (token != renderToken || index != current) return@runOnUiThread
                if (picture == null) {
                    toast(getString(R.string.print_no_size))
                    return@runOnUiThread
                }
                counts[index] = picture.first
                picture.second?.let {
                    sheets[index].bitmap = it
                    if (documentMode) {
                        sheets[index].landscape = it.width > it.height
                        sheets[index].rotation = 0
                    }
                }
                pageCount = picture.first
                preview.invalidate()
                fullView?.invalidate()
                updatePageRow()
            }
        }.start()
    }

    /** An office file becomes a PDF right here, then behaves like any PDF. */
    private fun convertItem(index: Int) {
        val item = items[index]
        findViewById<TextView>(R.id.pageCountText).text =
            getString(R.string.print_converting, item.name)
        Office.convert(this, item.uri, item.name) { converted, error ->
            if (converted == null) {
                if (index == current) {
                    findViewById<TextView>(R.id.pageCountText).text =
                        error ?: getString(R.string.print_convert_failed)
                }
                return@convert
            }
            item.converted = converted.file
            item.meta = converted
            Thread {
                val (count, picture) = Office.preview(converted.file, 0)
                runOnUiThread {
                    item.pageSheet = pageMap(converted, count.coerceAtLeast(1))
                    sheets[index].bitmap = picture
                    counts[index] = count.coerceAtLeast(1)
                    pageOf[index] = 0
                    if (index != current) return@runOnUiThread
                    isPdf = true
                    page = 0
                    // The sheet follows the document's own page, not the last choice.
                    val portrait = picture == null || picture.width <= picture.height
                    sheets[index].landscape = !portrait
                    sheets[index].rotation = 0
                    pageCount = counts[index]
                    showCount(pageCount)
                    applyLock()
                    updatePageRow()
                    ready = true
                    preview.invalidate()
                    fullView?.invalidate()
                }
            }.start()
        }
    }

    /** Which printed page belongs to which sheet of the workbook. */
    private fun pageMap(converted: Office.Converted, count: Int): IntArray {
        val map = IntArray(count) { -1 }
        var page = 0
        converted.pages.forEachIndexed { sheet, pages ->
            repeat(pages) { if (page < count) map[page++] = sheet }
        }
        return if (page == count) map else IntArray(count) { -1 }
    }

    private fun sheetOfPage(): Int =
        if (items[current].meta?.perSheet == true) {
            items[current].pageSheet.getOrNull(page) ?: -1
        } else {
            -1
        }

    /** This one page gets the other paper; the rest of the book stays as it is. */
    private fun turnPage() {
        if (busy) return
        val item = items[current]
        val converted = item.meta ?: return
        val sheet = sheetOfPage()
        if (sheet < 0 || sheet >= converted.landscape.size) return
        val landscape = !converted.landscape[sheet]
        busy = true
        findViewById<TextView>(R.id.pageCountText).text = getString(R.string.print_repaging)
        Office.reorient(this, item.uri, item.name, converted, sheet, landscape) { fresh, error ->
            busy = false
            if (fresh == null) {
                toast(error ?: getString(R.string.print_no_size))
                showCount(counts[current])
                return@reorient
            }
            item.meta = fresh
            item.converted = fresh.file
            val count = Office.preview(fresh.file, 0).first.coerceAtLeast(1)
            counts[current] = count
            pageCount = count
            item.pageSheet = pageMap(fresh, count)
            page = page.coerceIn(0, count - 1)
            pageOf[current] = page
            showCount(count)
            updatePageRow()
            loadPage(current, page)
            toast(getString(if (landscape) R.string.print_page_landscape else R.string.print_page_portrait))
        }
    }

    /** The picture for one file, or the chosen page of its document, plus its page count. */
    private fun loadItem(index: Int) {
        val item = items[index]
        if (item.isOffice && item.converted == null) {
            convertItem(index)
            return
        }
        val wanted = pageOf[index]
        val token = ++renderToken
        Thread {
            var picture: Bitmap? = null
            var count = 1
            var error: String? = null
            try {
                if (item.isPdf || item.isOffice) {
                    val rendered = renderPage(item, wanted)
                    count = rendered.first
                    picture = rendered.second
                } else {
                    val bytes = raw(item.uri)
                    if (bytes == null) {
                        error = getString(R.string.print_no_size)
                    } else {
                        picture = decodeBytes(bytes)
                        if (picture == null) error = getString(R.string.print_no_size)
                    }
                }
            } catch (e: Exception) {
                error = e.message ?: getString(R.string.print_no_size)
            }

            runOnUiThread {
                if (token != renderToken || index != current) return@runOnUiThread
                counts[index] = count
                if (picture != null) {
                    originals[index] = picture
                    sheets[index].bitmap = withGamma(picture, Prefs.contrast(this))
                }
                if (picture != null) {
                    preview.invalidate()
                    fullView?.invalidate()
                }
                pageCount = count
                showCount(count)
                updatePageRow()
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

    /**
     * Turn the picture itself a quarter clockwise, so the file is upright from
     * then on: the same absolute 90/180/270/360 steps, however many times the
     * button is pressed. A collage is left alone.
     */
    private fun rotateCurrentImage() {
        val index = current
        val item = items[index]
        if (!item.isImage) return
        toast(getString(R.string.print_turning))
        Thread {
            val file = try {
                turnImageFile(item.uri)
            } catch (e: Exception) {
                null
            }
            runOnUiThread {
                if (file == null) {
                    toast(getString(R.string.print_no_size))
                    return@runOnUiThread
                }
                items[index] = Item(Uri.fromFile(file), item.name, "image/jpeg")
                // The new picture must actually be read again: showItem keeps
                // the old bitmap when it is already there.
                sheets[index].bitmap = null
                sheets[index].rotation = 0
                sheets[index].touch()
                showItem(index)
                toast(getString(R.string.print_turned))
            }
        }.start()
    }

    private fun turnImageFile(uri: Uri): File? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / sample > 4000) sample *= 2
        val options = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = decodeConfig()
        }
        val source = contentResolver.openInputStream(uri)
            ?.use { BitmapFactory.decodeStream(it, null, options) } ?: return null
        val matrix = android.graphics.Matrix().apply { postRotate(90f) }
        val turned = Bitmap.createBitmap(source, 0, 0, source.width, source.height, matrix, true)
        if (turned !== source) source.recycle()
        val file = File(cacheDir, "turn-${System.currentTimeMillis()}.jpg")
        FileOutputStream(file).use { turned.compress(Bitmap.CompressFormat.JPEG, 95, it) }
        turned.recycle()
        return file
    }

    /** Pre-print is colour; this switches every sheet to the printer's view. */
    private var bwPreview = false

    /** The untouched page bitmaps; the shown ones carry the print gamma. */
    private val originals = mutableMapOf<Int, android.graphics.Bitmap>()

    /** The same curve the printer gets, applied to the preview picture. */
    private fun withGamma(source: android.graphics.Bitmap, percent: Int): android.graphics.Bitmap {
        if (percent == 100) return source
        val gamma = percent.coerceIn(40, 400) / 100.0
        val lut = IntArray(256) { i ->
            (255.0 * Math.pow(i / 255.0, gamma)).toInt().coerceIn(0, 255)
        }
        val out = source.copy(source.config ?: Bitmap.Config.ARGB_8888, true)
        // Band by band: a full-size IntArray cost another copy of the picture and
        // that is what pushed big photos into out-of-memory on small phones.
        val width = out.width
        val rows = minOf(256, out.height)
        val band = IntArray(width * rows)
        var y = 0
        while (y < out.height) {
            val h = minOf(rows, out.height - y)
            val slice = if (h == rows) band else IntArray(width * h)
            out.getPixels(slice, 0, width, 0, y, width, h)
            for (i in slice.indices) {
                val c = slice[i]
                val r = lut[(c shr 16) and 0xff]
                val g = lut[(c shr 8) and 0xff]
                val b = lut[c and 0xff]
                slice[i] = (c and 0xff000000.toInt()) or (r shl 16) or (g shl 8) or b
            }
            out.setPixels(slice, 0, width, 0, y, width, h)
            y += h
        }
        return out
    }

    private fun refreshContrast(value: Int) {
        for ((index, original) in originals) {
            val old = sheets[index].bitmap
            sheets[index].bitmap = withGamma(original, value)
            if (old != null && old !== original && old !== sheets[index].bitmap) old.recycle()
        }
        preview.invalidate()
        fullView?.invalidate()
    }

    private fun toggleBw(button: TextView) {
        bwPreview = !bwPreview
        for (state in sheets) {
            state.gray = bwPreview
            state.touch()
        }
        styleBw(button)
        preview.invalidate()
        fullView?.invalidate()
    }

    private fun styleBw(button: TextView) {
        button.setBackgroundResource(
            if (bwPreview) R.drawable.pill_accent else R.drawable.pill_outline,
        )
        button.setTextColor(
            if (bwPreview) attrColor(R.attr.onAccent) else accentColor(),
        )
    }

    /**
     * Two ways out of the scan: the cropped picture itself, with no sheet
     * behind it, or a PDF where every page sits on A4 exactly as it was laid
     * out in the pre-print window.
     */
    private fun savePages(pdf: Boolean) {
        val states = sections()
        if (states.isEmpty()) {
            toast(getString(R.string.print_no_size))
            return
        }
        toast(getString(R.string.print_saving))
        val name = "scan-" + System.currentTimeMillis()
        Thread {
            val ok = if (pdf) {
                CollageSaver.sheetsPdf(this, states, name)
            } else {
                var all = true
                states.forEachIndexed { i, state ->
                    val bitmap = state.bitmap
                    if (bitmap == null) {
                        all = false
                    } else if (!CollageSaver.page(this, bitmap.copy(Bitmap.Config.ARGB_8888, false), "$name-$i")) {
                        all = false
                    }
                }
                all
            }
            runOnUiThread {
                toast(
                    if (ok) {
                        if (pdf) {
                            getString(R.string.print_saved_pdf_path)
                        } else {
                            getString(R.string.print_saved_image_path)
                        }
                    } else {
                        getString(R.string.print_save_failed)
                    },
                )
            }
        }.start()
    }

    /**
     * A test sheet drawn for the purpose: five bands, the same content at five
     * print contrasts, big enough to judge on paper. Each band carries printed
     * text, a pale pencil line, hairlines, symbols and a short gradient, so it
     * is obvious where the faint strokes survive and where the paper starts to
     * speckle.
     */
    /** Explains the calibration before a sheet of paper is spent on it. */
    private fun askContrast() {
        android.app.AlertDialog.Builder(this)
            .setTitle(R.string.contrast_calibration_title)
            .setMessage(R.string.contrast_calibration_text)
            .setPositiveButton(R.string.contrast_calibration_send) { _, _ ->
                printContrastTest()
            }
            .setNegativeButton(R.string.cancel, null)
            .show()
    }

    private fun printContrastTest() {
        if (Prefs.mode(this) !in listOf("direct", "usb")) {
            toast(getString(R.string.print_test_direct))
            return
        }
        val host = Prefs.routerHost(this)
        if (host.isBlank()) {
            toast(getString(R.string.print_test_no_router))
            return
        }
        ContrastTest.start(
            this,
            host,
            R.string.print_test_preparing,
            R.string.print_test_sent,
            R.string.print_test_failed,
        )
    }

    /** One sheet state per file in the queue, in order. */
    private fun sections(): List<SheetState> = sheets.take(items.size)

    private fun openFullPreview() {        val dialog = Dialog(this, android.R.style.Theme_Black_NoTitleBar_Fullscreen)
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.BLACK)
        }
        val box = FrameLayout(this)
        val view = SheetPreviewView(this).apply {
            state = sheet
            interactive = !documentMode || unlocked
        }
        val collageView = CollageView(this).apply {
            // The same list as the small preview: a move here moves there too.
            photos = collagePreview.photos
            grid = collagePreview.grid
        }
        box.addView(
            view,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            ),
        )
        box.addView(
            collageView,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            ),
        )
        root.addView(
            box,
            LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f),
        )

        val accent = accentColor()
        fun pill(text: String, size: Float): TextView = TextView(this).apply {
            this.text = text
            textSize = size
            gravity = Gravity.CENTER
            setTextColor(accent)
            setBackgroundResource(R.drawable.pill_outline)
            isClickable = true
            layoutParams = LinearLayout.LayoutParams(dp(44), dp(44))
        }
        fun icon(res: Int): ImageView = ImageView(this).apply {
            setImageResource(res)
            setColorFilter(accent)
            setBackgroundResource(R.drawable.pill_outline)
            setPadding(dp(12), dp(12), dp(12), dp(12))
            layoutParams = LinearLayout.LayoutParams(dp(44), dp(44))
            isClickable = true
        }

        // Collage controls live in the big view too: that is where a photo is
        // actually easy to place by hand.
        val collageToggle = TextView(this).apply {
            textSize = 14f
            gravity = Gravity.CENTER
            setTextColor(accent)
            setBackgroundResource(R.drawable.pill_outline)
            isClickable = true
            setPadding(dp(16), 0, dp(16), 0)
            setOnClickListener { toggleCollage() }
        }
        val toggleParams = LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            dp(44),
        )
        toggleParams.setMargins(dp(30), dp(6), dp(30), 0)
        root.addView(collageToggle, toggleParams)

        val modeRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(30), dp(6), dp(30), 0)
        }
        val gridButton = pill(getString(R.string.collage_grid), 13f)
        val freeButton = pill(getString(R.string.collage_free), 13f)
        gridButton.setPadding(dp(16), 0, dp(16), 0)
        freeButton.setPadding(dp(16), 0, dp(16), 0)
        gridButton.setOnClickListener { setCollageMode(true) }
        freeButton.setOnClickListener { setCollageMode(false) }
        modeRow.addView(
            gridButton,
            LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(40)),
        )
        modeRow.addView(
            freeButton,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                dp(40),
            ).apply { marginStart = dp(8) },
        )
        root.addView(modeRow)

        // Queue navigation and a reset stay in the full-screen view too.
        val nav = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(30, 4, 30, 0)
        }
        val prev = pill("‹", 22f)
        val next = pill("›", 22f)
        val index = TextView(this).apply {
            text = "${current + 1} / ${items.size}"
            textSize = 14f
            gravity = Gravity.CENTER
            setTextColor(Color.WHITE)
        }
        val reset = icon(R.drawable.ic_reset).apply { setOnClickListener { sheet.reset() } }
        // A page that came out sideways is fixed here, not by tilting the phone.
        val turn = TextView(this).apply {
            text = getString(R.string.scan_turn)
            textSize = 13f
            gravity = Gravity.CENTER
            setTextColor(accent)
            setBackgroundResource(R.drawable.pill_outline)
            isClickable = true
            setPadding(dp(10), 0, dp(10), 0)
        }
        turn.setOnClickListener { rotateCurrentImage() }
        nav.addView(prev)
        nav.addView(index, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        nav.addView(next)
        nav.addView(turn, LinearLayout.LayoutParams(dp(62), dp(44)).apply { marginStart = dp(10) })
        nav.addView(reset, LinearLayout.LayoutParams(dp(44), dp(44)).apply { marginStart = dp(8) })
        root.addView(nav)

        // Pages of a document, and the lock that allows moving its layout.
        val pageNav = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(30, 4, 30, 0)
        }
        val prevPage = pill("‹", 22f)
        val nextPage = pill("›", 22f)
        val pageIndex = TextView(this).apply {
            textSize = 14f
            gravity = Gravity.CENTER
            setTextColor(Color.WHITE)
        }
        val lock = icon(R.drawable.ic_lock)
        pageNav.addView(prevPage)
        pageNav.addView(
            pageIndex,
            LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
        )
        pageNav.addView(nextPage)
        pageNav.addView(lock, LinearLayout.LayoutParams(dp(44), dp(44)).apply { marginStart = dp(10) })
        root.addView(pageNav)

        fun syncDoc() {
            reset.visibility = if (items[current].isImage) View.VISIBLE else View.GONE
            val multi = documentMode && pageCount > 1
            prevPage.visibility = if (multi) View.VISIBLE else View.GONE
            nextPage.visibility = if (multi) View.VISIBLE else View.GONE
            pageIndex.text =
                if (documentMode) getString(R.string.print_page_short, page + 1, pageCount) else ""
            prevPage.alpha = if (page > 0) 1f else 0.35f
            nextPage.alpha = if (page < pageCount - 1) 1f else 0.35f
            lock.setImageResource(if (unlocked) R.drawable.ic_lock_open else R.drawable.ic_lock)
            lock.contentDescription =
                getString(if (unlocked) R.string.print_lock else R.string.print_unlock)
            view.interactive = !documentMode || unlocked
        }

        val hint = TextView(this).apply {
            setTextColor(Color.parseColor("#B8C8BE"))
            textSize = 12.5f
            gravity = Gravity.CENTER
            setPadding(0, 10, 0, 4)
        }
        root.addView(hint)

        fun syncAll() {
            val on = collageOn
            view.visibility = if (on) View.GONE else View.VISIBLE
            collageView.visibility = if (on) View.VISIBLE else View.GONE
            collageToggle.visibility = if (canCollage()) View.VISIBLE else View.GONE
            collageToggle.text = getString(
                if (on) R.string.collage_toggle_off else R.string.collage_toggle,
            )
            modeRow.visibility = if (on) View.VISIBLE else View.GONE
            styleModes(gridButton, freeButton, collageView.grid)
            // Do not touch the activity's rows from here: this dialog sits on
            // top of them, and hiding the scan's save/print row made it
            // disappear for good after closing the full-screen view. The
            // activity's own collage state is applied on dismiss.
            nav.visibility = if (!on && (items.size > 1 || items[current].isImage)) {
                View.VISIBLE
            } else {
                View.GONE
            }
            val many = items.size > 1
            prev.visibility = if (many) View.VISIBLE else View.GONE
            next.visibility = if (many) View.VISIBLE else View.GONE
            turn.visibility = if (!on && items[current].isImage) View.VISIBLE else View.GONE
            pageNav.visibility = if (!on && documentMode) View.VISIBLE else View.GONE
            hint.text = getString(
                when {
                    on -> R.string.collage_gesture
                    documentMode -> R.string.print_fullscreen_hint_doc
                    else -> R.string.print_fullscreen_hint
                },
            )
            if (on) collageView.invalidate()
        }

        prevPage.setOnClickListener {
            showPage(page - 1)
            syncDoc()
            syncAll()
            view.invalidate()
        }
        nextPage.setOnClickListener {
            showPage(page + 1)
            syncDoc()
            syncAll()
            view.invalidate()
        }
        lock.setOnClickListener {
            setUnlocked(!unlocked)
            syncDoc()
            syncAll()
        }
        prev.setOnClickListener {
            if (current > 0) {
                showItem(current - 1)
                view.state = sheet
                index.text = "${current + 1} / ${items.size}"
                syncDoc()
                syncAll()
                view.invalidate()
            }
        }
        next.setOnClickListener {
            if (current < items.lastIndex) {
                showItem(current + 1)
                view.state = sheet
                index.text = "${current + 1} / ${items.size}"
                syncDoc()
                syncAll()
                view.invalidate()
            }
        }
        syncDoc()
        syncAll()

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
        fullCollage = collageView
        fullGridBtn = gridButton
        fullFreeBtn = freeButton
        fullSync = { syncAll() }
        dialog.setOnDismissListener {
            fullView = null
            fullCollage = null
            fullGridBtn = null
            fullFreeBtn = null
            fullSync = null
            collagePreview.invalidate()
            if (collageOn) applyCollageUi()
        }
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

    /** All photos of the queue on one page, or back to a page each. */
    private fun toggleCollage() {
        if (collageBusy) return
        if (collageOn) {
            collageOn = false
            collagePreview.photos.forEach { it.bitmap.recycle() }
            collagePreview.photos.clear()
            collagePreview.invalidate()
            applyCollageUi()
            showItem(current)
            return
        }
        collageBusy = true
        findViewById<TextView>(R.id.collageToggle).text = getString(R.string.collage_loading)
        Thread {
            val bitmaps = items.mapNotNull {
                try {
                    decode(it.uri, 1500)
                } catch (e: Exception) {
                    null
                }
            }
            runOnUiThread {
                collageBusy = false
                if (bitmaps.isEmpty()) {
                    applyCollageUi()
                    toast(getString(R.string.print_no_size))
                    return@runOnUiThread
                }
                collagePreview.photos.clear()
                bitmaps.forEach { collagePreview.photos.add(CollageView.Photo(it)) }
                collagePreview.grid = true
                collageOn = true
                setCollageMode(true)
                applyCollageUi()
                collagePreview.invalidate()
            }
        }.start()
    }

    private fun setCollageMode(grid: Boolean) {
        collagePreview.grid = grid
        if (!grid) collagePreview.enterFreeFromGrid()
        styleModes(findViewById(R.id.collageGrid), findViewById(R.id.collageFree), grid)
        fullCollage?.grid = grid
        fullGridBtn?.let { gridButton ->
            fullFreeBtn?.let { freeButton -> styleModes(gridButton, freeButton, grid) }
        }
        collagePreview.invalidate()
        fullCollage?.invalidate()
    }

    private fun styleModes(gridButton: TextView, freeButton: TextView, grid: Boolean) {
        gridButton.setBackgroundResource(
            if (grid) R.drawable.pill_accent else R.drawable.pill_outline,
        )
        freeButton.setBackgroundResource(
            if (grid) R.drawable.pill_outline else R.drawable.pill_accent,
        )
        gridButton.setTextColor(attrColor(if (grid) R.attr.onAccent else R.attr.accent))
        freeButton.setTextColor(attrColor(if (grid) R.attr.accent else R.attr.onAccent))
    }

    private fun applyCollageUi() {
        val on = collageOn
        findViewById<View>(R.id.preview).visibility = if (on) View.GONE else View.VISIBLE
        findViewById<View>(R.id.collagePreview).visibility = if (on) View.VISIBLE else View.GONE
        findViewById<View>(R.id.collageTools).visibility = if (on) View.VISIBLE else View.GONE
        findViewById<View>(R.id.collageToggle).visibility =
            if (canCollage()) View.VISIBLE else View.GONE
        findViewById<TextView>(R.id.collageToggle).text = getString(
            if (on) R.string.collage_toggle_off else R.string.collage_toggle,
        )
        findViewById<View>(R.id.navRow).visibility =
            if (!on && items.size > 1) View.VISIBLE else View.GONE
        if (on) {
            findViewById<View>(R.id.pageRow).visibility = View.GONE
            findViewById<View>(R.id.scaleRow).visibility = View.GONE
            findViewById<View>(R.id.orientationLabel).visibility = View.GONE
            findViewById<View>(R.id.orientationGroup).visibility = View.GONE
            findViewById<TextView>(R.id.pageCountText).text =
                getString(R.string.collage_gesture)
            findViewById<TextView>(R.id.fileName).text =
                getString(R.string.print_collage_name, collagePreview.photos.size)
        }
        fullSync?.invoke()
    }

    private fun attrColor(attr: Int): Int {
        val values = obtainStyledAttributes(intArrayOf(attr))
        return try {
            values.getColor(0, Color.WHITE)
        } finally {
            values.recycle()
        }
    }

    private fun saveCollage(asPdf: Boolean) {
        if (busy || collageBusy || collagePreview.photos.isEmpty()) return
        if (!collageWritable(asPdf)) return
        busy = true
        val layer = collagePreview.snapshot()
        val name = "collage-" +
            java.text.SimpleDateFormat("yyyyMMdd-HHmmss", java.util.Locale.US)
                .format(java.util.Date())
        Thread {
            val ok = if (asPdf) {
                CollageSaver.pdf(this, layer, name)
            } else {
                CollageSaver.gallery(this, layer, name)
            }
            runOnUiThread {
                busy = false
                toast(
                    getString(
                        if (ok) {
                            if (asPdf) R.string.collage_saved_pdf_path else R.string.collage_saved_path
                        } else {
                            R.string.collage_save_failed
                        },
                    ),
                )
            }
        }.start()
    }

    /** Android 8 and 9 need the old permission to write into Pictures and Downloads. */
    private fun collageWritable(asPdf: Boolean): Boolean {
        if (Build.VERSION.SDK_INT >= 29) return true
        // Android 5 has no runtime permissions at all: the manifest grant is
        // enough, and checkSelfPermission would throw NoSuchMethodError.
        if (Build.VERSION.SDK_INT < 23) return true
        if (checkSelfPermission(android.Manifest.permission.WRITE_EXTERNAL_STORAGE) ==
            android.content.pm.PackageManager.PERMISSION_GRANTED
        ) {
            return true
        }
        pendingCollageSave = asPdf
        requestPermissions(
            arrayOf(android.Manifest.permission.WRITE_EXTERNAL_STORAGE),
            askCollageStorage,
        )
        return false
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != askCollageStorage) return
        val pdf = pendingCollageSave
        pendingCollageSave = null
        if (grantResults.firstOrNull() == android.content.pm.PackageManager.PERMISSION_GRANTED &&
            pdf != null
        ) {
            saveCollage(pdf)
        } else {
            toast(getString(R.string.collage_save_failed))
        }
    }

    private fun composeCollage(layer: CollageView.Layer): ByteArray {
        val document = PdfDocument()
        val page = document.startPage(PdfDocument.PageInfo.Builder(595, 842, 1).create())
        page.canvas.drawColor(Color.WHITE)
        CollageView.drawLayer(page.canvas, RectF(0f, 0f, 595f, 842f), layer)
        document.finishPage(page)
        val out = ByteArrayOutputStream()
        document.writeTo(out)
        document.close()
        return out.toByteArray()
    }

    /** The page(s) of the current item, ready to print or to keep. */
    private fun currentPdf(index: Int = current): ByteArray? {
        val item = items.getOrNull(index) ?: return null
        return try {
            when {
                item.isOffice -> item.converted?.readBytes()
                item.isPdf -> raw(item.uri)
                item.isImage -> composeSheet(index)
                else -> null
            }
        } catch (e: Exception) {
            null
        }
    }

    /** Put the current job into the print queue: no printer needed right now. */
    private fun queueCurrent() {
        // A collage is one sheet made of many photos: it has to go to the queue
        // as that sheet, not as whichever photo happened to be under the finger.
        val collage = if (collageOn) collagePreview.snapshot() else null
        if (collage != null) {
            if (collage.photos.isEmpty()) {
                toast(getString(R.string.print_collage_empty))
                return
            }
            if (busy || collageBusy) return
            busy = true
            Thread {
                val pdf = try {
                    composeCollage(collage)
                } catch (e: Exception) {
                    null
                }
                val added = pdf?.let {
                    QueueStore.addBytes(this, it, getString(R.string.print_collage_name, collage.photos.size))
                }
                runOnUiThread {
                    busy = false
                    toast(
                        if (added != null) getString(R.string.print_queued, added.name, added.pages)
                        else getString(R.string.print_queue_failed),
                    )
                }
            }.start()
            return
        }
        val pdf = currentPdf() ?: run {
            toast(getString(R.string.print_not_prepared))
            return
        }
        val name = items.getOrNull(current)?.name ?: getString(R.string.print_document_lower)
        val added = QueueStore.addBytes(this, pdf, name)
        toast(
            if (added != null) getString(R.string.print_queued, added.name, added.pages)
            else getString(R.string.print_queue_failed),
        )
    }

    /** The button itself says the job is running, so nobody presses it twice. */
    private var printPulse: Animator? = null

    private fun setPrinting(on: Boolean) {
        val button = findViewById<Button>(R.id.printNow)
        printPulse?.cancel()
        printPulse = null
        button.alpha = 1f
        button.isEnabled = !on
        if (on) {
            button.text = getString(R.string.print_working)
            val pulse = ObjectAnimator.ofFloat(button, "alpha", 1f, 0.55f)
            pulse.duration = 700
            pulse.repeatMode = ObjectAnimator.REVERSE
            pulse.repeatCount = ObjectAnimator.INFINITE
            pulse.start()
            printPulse = pulse
        } else {
            button.text = getString(R.string.print_now)
        }
    }

    private fun send() {
        if (!ready || busy) {
            toast(getString(R.string.print_preparing))
            return
        }
        val mode = Prefs.mode(this)
        if (mode == "direct" || mode == "usb") {
            if (mode == "usb" && UsbPrint.attached(this) == null) {
                val text = getString(R.string.print_cable_off)
                findViewById<TextView>(R.id.result).text = text
                toast(text)
                return
            }
            sendDirect()
            return
        }
        if (Prefs.port(this) == 9100) {
            val text = getString(R.string.port_9100)
            findViewById<TextView>(R.id.result).text = text
            toast(text)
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
            toast(getString(R.string.print_set_host))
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
            // A document's pages already carry their own size: the computer
            // turns every landscape page by itself. A global «landscape» here
            // would turn the portrait pages of a mixed document as well.
            landscape = !documentMode && sheet.landscape,
            quality = quality,
        )

        val result = findViewById<TextView>(R.id.result)
        result.text = getString(R.string.print_sending)
        setPrinting(true)

        if (collageOn) {
            sendCollage(options, host)
            return
        }

        Thread {
            var sent = 0
            var failure: String? = null
            if (!Ipp.identity(host, Prefs.port(this))) {
                failure = getString(R.string.print_wrong_host, host, Prefs.port(this))
            } else for ((index, item) in items.withIndex()) {
                try {
                    val pdf = when {
                        item.isOffice -> item.converted?.readBytes()
                            ?: throw IllegalStateException(getString(R.string.print_file_not_converted))
                        item.isPdf -> raw(item.uri)
                            ?: throw IllegalStateException(getString(R.string.print_file_unreadable))
                        item.isImage -> composeSheet(index)
                        else -> throw IllegalStateException(getString(R.string.print_format_unsupported))
                    }
                    val perItem = options.copy(
                        pages = if (items.size == 1 && (item.isPdf || item.isOffice)) pages else emptyList(),
                    )
                    val answer = Ipp.send(this, host, Prefs.port(this), pdf, item.name, perItem)
                    if (answer != null) {
                        failure = "${item.name}: $answer"
                        break
                    }
                    sent++
                } catch (e: Exception) {
                    failure = "${item.name}: ${e.message ?: getString(R.string.print_error)}"
                    break
                }
            }
            val answer = failure ?: when {
                sent > 1 -> getString(R.string.print_sent_files, sent)
                sent == 1 -> getString(R.string.print_sent)
                else -> getString(R.string.print_nothing_sent)
            }
            Prefs.setLastResult(this, answer)
            runOnUiThread {
                result.text = answer
                if (failure != null) showFailure(answer) else toast(answer)
                setPrinting(false)
            }
        }.start()
    }

    /**
     * A jam or an open cover is the printer's own message, and it has to be
     * impossible to miss: a toast slides away and the person is left thinking
     * the page went out.
     */
    private fun showFailure(text: String) {
        if (isFinishing || isDestroyed) return
        android.app.AlertDialog.Builder(this)
            .setTitle(R.string.print_failed_title)
            .setMessage(text)
            .setPositiveButton(android.R.string.ok, null)
            .show()
    }

    /** A page straight to the printer: by cable (OTG) if it is plugged into the phone, else through the router. */
    private fun sendDirect() {
        val cv = Prefs.contrast(this)
        val host = Prefs.routerHost(this)
        // A printer on the phone's own cable wins: it answers, so the engine can
        // print without stopping between sheets, and no network is involved.
        val usbDevice = UsbPrint.attached(this)
        if (usbDevice == null && host.isBlank()) {
            val text = getString(R.string.print_set_router)
            findViewById<TextView>(R.id.result).text = text
            toast(text)
            return
        }
        val pages = ranges()
        if (pages == null) {
            toast(getString(R.string.print_range_bad))
            return
        }
        if (pages.any { it.last > pageCount } && documentMode) {
            toast(getString(R.string.print_range_out, pageCount))
            return
        }
        val quality = when (findViewById<RadioGroup>(R.id.qualityGroup).checkedRadioButtonId) {
            R.id.qualityDraft -> "draft"
            R.id.qualityText -> "text"
            else -> "photo"
        }
        Prefs.setQuality(this, quality)
        val result = findViewById<TextView>(R.id.result)
        result.text =
            if (usbDevice != null) getString(R.string.print_opening_cable)
            else getString(R.string.print_checking, host)
        setPrinting(true)

        val perItemPages = if (items.size == 1 && (items[0].isPdf || items[0].isOffice)) {
            pages
        } else {
            emptyList()
        }
        val collage = if (collageOn) collagePreview.snapshot() else null

        Thread {
            var sent = 0
            var failure: String? = null
            var pendingPdf: ByteArray? = null
            var pendingName = ""
            var opened: UsbPrint.Session? = null
            var openError = ""
            if (usbDevice != null) {
                val (session, reason) = UsbPrint.open(this, usbDevice)
                opened = session
                openError = reason
            }
            val session = opened
            if (usbDevice != null && session == null) {
                failure = getString(R.string.print_cable_failed, openError)
            } else {
                try {
                    if (collage != null) {
                        if (collage.photos.isEmpty()) {
                            failure = getString(R.string.print_nothing_sent)
                        } else {
                            val pdf = composeCollage(collage)
                            val answer =
                                CaptPrint.printPdf(this, pdf, host, emptyList(), quality, cv, session) { n, total ->
                                    runOnUiThread { result.text = getString(R.string.print_collage_page, n, total) }
                                }
                            if (answer.isNotEmpty()) failure = answer else sent = 1
                        }
                    } else for ((index, item) in items.withIndex()) {
                        val pdf = when {
                            item.isOffice -> item.converted?.readBytes()
                                ?: throw IllegalStateException(getString(R.string.print_file_not_converted))
                            item.isPdf -> raw(item.uri)
                                ?: throw IllegalStateException(getString(R.string.print_file_unreadable))
                            item.isImage -> composeSheet(index)
                            else -> throw IllegalStateException(getString(R.string.print_format_unsupported))
                        }
                        pendingPdf = pdf
                        pendingName = item.name
                        val answer =
                            CaptPrint.printPdf(this, pdf, host, perItemPages, quality, cv, session) { n, total ->
                                runOnUiThread {
                                    result.text = getString(R.string.print_page_progress, item.name, n, total)
                                }
                            }
                        if (answer.isNotEmpty()) {
                            failure = "${item.name}: $answer"
                            break
                        }
                        sent++
                    }
                } catch (e: Exception) {
                    failure = e.message ?: getString(R.string.print_error)
                }
            }
            session?.close()
            val answer = failure ?: when {
                sent > 1 -> getString(R.string.print_sent_files, sent)
                sent == 1 -> getString(R.string.print_sent)
                else -> getString(R.string.print_nothing_sent)
            }
            Prefs.setLastResult(this, answer)
            runOnUiThread {
                result.text = answer
                if (failure == null && sent > 0 && queueId.isNotEmpty()) {
                    // A job that really printed leaves the queue.
                    QueueStore.removeById(this, queueId)
                    queueId = ""
                }
                if (failure != null && pendingPdf != null) {
                    offerQueue(pendingPdf!!, pendingName, answer)
                } else {
                    toast(answer)
                }
                setPrinting(false)
            }
        }.start()
    }

    /** The printer is not there: offer to keep the job until it is. */
    private fun offerQueue(pdf: ByteArray, name: String, reason: String) {
        if (isFinishing || isDestroyed) return
        android.app.AlertDialog.Builder(this)
            .setTitle(R.string.queue_offer_title)
            .setMessage(getString(R.string.print_offer_queue, reason, name))
            .setPositiveButton(R.string.queue_offer_add) { _, _ ->
                val added = QueueStore.addBytes(this, pdf, name)
                toast(
                    if (added != null) getString(R.string.print_queued, added.name, added.pages)
                    else getString(R.string.print_queue_failed),
                )
            }
            .setNegativeButton(R.string.queue_offer_skip, null)
            .show()
    }

    /** One job with one page: every photo of the queue on it. */
    private fun sendCollage(options: Ipp.Options, host: String) {
        val result = findViewById<TextView>(R.id.result)
        val layer = collagePreview.snapshot()
        if (layer.photos.isEmpty()) {
            result.text = getString(R.string.print_nothing_sent)
            setPrinting(false)
            return
        }
        Thread {
            var failure: String? = null
            try {
                val pdf = composeCollage(layer)
                failure = Ipp.send(
                    this,
                    host,
                    Prefs.port(this),
                    pdf,
                    getString(R.string.print_collage_title, layer.photos.size),
                    options.copy(pages = emptyList(), landscape = false),
                )
            } catch (e: Exception) {
                failure = e.message ?: getString(R.string.print_error)
            }
            val answer = failure ?: getString(R.string.print_sent)
            Prefs.setLastResult(this, answer)
            runOnUiThread {
                result.text = answer
                toast(answer)
                setPrinting(false)
            }
        }.start()
    }

    /**
     * A4 at 300 dpi is 2480 px on the long side — the very sheet this picture is
     * printed on. Anything smaller is what made text soft in the preview and on
     * paper: a 4000 px photo was being cut to 1600.
     */
    private val printSide = 2480

    /** Phones with a small heap get 16-bit pixels: the same pixels, half the memory. */
    private fun decodeConfig(): Bitmap.Config =
        if (Runtime.getRuntime().maxMemory() < 320L * 1024 * 1024) {
            Bitmap.Config.RGB_565
        } else {
            Bitmap.Config.ARGB_8888
        }

    private fun decodeBytes(bytes: ByteArray): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        // inSampleSize goes in powers of two, so "just below 2480" meant 2000 and
        // lost a quarter of the detail. The ceiling is the photo's own size up to
        // 4000 px: the sheet downscales from that, which keeps text crisp.
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / sample > 4000) {
            sample *= 2
        }
        val options = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = decodeConfig()
        }
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
    }

    /** A photo at a size that keeps it sharp without eating memory. */
    private fun decode(uri: Uri, max: Int = 2480): Bitmap {
        val bytes = raw(uri) ?: throw IllegalStateException(getString(R.string.print_file_unreadable))
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / sample > 4000) {
            sample *= 2
        }
        val decode = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = decodeConfig()
        }
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, decode)
            ?: throw IllegalStateException(getString(R.string.print_image_unreadable))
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

        val paper = Bitmap.createBitmap(px, py, decodeConfig())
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
