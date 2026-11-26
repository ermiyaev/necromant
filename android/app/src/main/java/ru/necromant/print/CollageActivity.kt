package ru.necromant.print

import android.app.Activity
import android.content.ContentValues
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.RectF
import android.graphics.pdf.PdfDocument
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.MediaStore
import android.view.View
import android.widget.TextView
import android.widget.Toast
import java.io.File
import java.io.FileOutputStream
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * Photos on one A4 page: a grid of cells or a free sheet where each picture is
 * moved by hand. The result goes to the gallery as a picture or to a PDF, and
 * both are drawn by the same code as the preview.
 */
class CollageActivity : Activity() {
    private val pickPhotos = 71
    private val askStorage = 72
    private val maxPhotos = 12

    private lateinit var collage: CollageView
    private lateinit var hint: TextView
    private var busy = false
    private var pendingSave: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_collage)

        collage = findViewById(R.id.collage)
        collage.emptyText = getString(R.string.collage_empty)
        hint = findViewById(R.id.hint)

        findViewById<TextView>(R.id.back).setOnClickListener { finish() }
        findViewById<TextView>(R.id.modeGrid).setOnClickListener { setMode(true) }
        findViewById<TextView>(R.id.modeFree).setOnClickListener { setMode(false) }
        findViewById<TextView>(R.id.addPhotos).setOnClickListener { pick() }
        findViewById<TextView>(R.id.saveGallery).setOnClickListener { saveGallery() }
        findViewById<TextView>(R.id.savePdf).setOnClickListener { savePdf() }

        collage.onChanged = { refreshHint() }
        setMode(true)
    }

    private fun setMode(grid: Boolean) {
        collage.grid = grid
        val on = findViewById<TextView>(R.id.modeGrid)
        val off = findViewById<TextView>(R.id.modeFree)
        on.setBackgroundResource(if (grid) R.drawable.pill_accent else R.drawable.pill_outline)
        off.setBackgroundResource(if (grid) R.drawable.pill_outline else R.drawable.pill_accent)
        on.setTextColor(color(if (grid) R.attr.onAccent else R.attr.accent))
        off.setTextColor(color(if (grid) R.attr.accent else R.attr.onAccent))
        refreshHint()
    }

    private fun color(attr: Int): Int {
        val values = obtainStyledAttributes(intArrayOf(attr))
        return try {
            values.getColor(0, Color.WHITE)
        } finally {
            values.recycle()
        }
    }

    private fun refreshHint() {
        val empty = collage.photos.isEmpty()
        hint.visibility = if (empty) View.GONE else View.VISIBLE
        hint.text = getString(R.string.collage_gesture)
    }

    private fun pick() {
        if (busy) return
        if (collage.photos.size >= maxPhotos) {
            toast("Не больше $maxPhotos фото на лист")
            return
        }
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "image/*"
            putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        }
        startActivityForResult(intent, pickPhotos)
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != pickPhotos || resultCode != RESULT_OK) return
        val picked = mutableListOf<Uri>()
        val clip = data?.clipData
        if (clip != null) {
            for (index in 0 until clip.itemCount) picked.add(clip.getItemAt(index).uri)
        }
        data?.data?.let { if (picked.isEmpty()) picked.add(it) }
        if (picked.isEmpty()) return
        load(picked.take(maxPhotos - collage.photos.size))
    }

    /** Decoding is slow and memory-hungry: one picture at a time, off the UI thread. */
    private fun load(uris: List<Uri>) {
        busy = true
        hint.visibility = View.VISIBLE
        hint.text = getString(R.string.collage_loading)
        Thread {
            val bitmaps = mutableListOf<Bitmap>()
            for (uri in uris) {
                decode(uri)?.let { bitmaps.add(it) }
            }
            runOnUiThread {
                busy = false
                bitmaps.forEach { bitmap ->
                    val index = collage.photos.size
                    collage.photos.add(
                        CollageView.Photo(
                            bitmap = bitmap,
                            x = (0.5f + ((index % 3) - 1) * 0.07f).coerceIn(0.2f, 0.8f),
                            y = (0.5f + ((index % 4) - 1.5f) * 0.07f).coerceIn(0.15f, 0.85f),
                            rotation = ((index % 5) - 2) * 4f,
                        ),
                    )
                }
                collage.invalidate()
                refreshHint()
                if (bitmaps.isEmpty()) toast(getString(R.string.print_no_size))
            }
        }.start()
    }

    private fun decode(uri: Uri): Bitmap? = try {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        contentResolver.openInputStream(uri)?.use {
            BitmapFactory.decodeStream(it, null, bounds)
        }
        var sample = 1
        while (bounds.outWidth / sample > 1600 || bounds.outHeight / sample > 1600) {
            sample *= 2
        }
        val options = BitmapFactory.Options().apply { inSampleSize = sample }
        contentResolver.openInputStream(uri)?.use {
            BitmapFactory.decodeStream(it, null, options)
        }
    } catch (e: Exception) {
        null
    }

    private fun stamp(): String =
        SimpleDateFormat("yyyyMMdd-HHmmss", Locale.US).format(Date())

    private fun saveGallery() {
        if (!ready()) return
        if (!legacyWritable("gallery")) return
        val layer = collage.snapshot()
        busy = true
        hint.visibility = View.VISIBLE
        hint.text = getString(R.string.collage_saving)
        val name = "collage-${stamp()}"
        Thread {
            var ok = false
            try {
                // 200 dpi A4: sharp enough for a phone screen and a home printer.
                val bitmap = CollageView.render(layer, 1654)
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
                    val uri = contentResolver.insert(
                        MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                        values,
                    )
                    if (uri != null) {
                        contentResolver.openOutputStream(uri)?.use {
                            bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)
                        }
                        values.clear()
                        values.put(MediaStore.Images.Media.IS_PENDING, 0)
                        contentResolver.update(uri, values, null, null)
                        ok = true
                    }
                } else {
                    val dir = File(
                        Environment.getExternalStoragePublicDirectory(
                            Environment.DIRECTORY_PICTURES,
                        ),
                        "Necromant",
                    ).apply { mkdirs() }
                    val file = File(dir, "$name.png")
                    FileOutputStream(file).use {
                        bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)
                    }
                    android.media.MediaScannerConnection.scanFile(
                        this,
                        arrayOf(file.absolutePath),
                        arrayOf("image/png"),
                        null,
                    )
                    ok = true
                }
                bitmap.recycle()
            } catch (e: Exception) {
                ok = false
            }
            runOnUiThread {
                busy = false
                refreshHint()
                toast(
                    getString(
                        if (ok) R.string.collage_saved else R.string.collage_save_failed,
                    ),
                )
            }
        }.start()
    }

    private fun savePdf() {
        if (!ready()) return
        if (!legacyWritable("pdf")) return
        val layer = collage.snapshot()
        busy = true
        hint.visibility = View.VISIBLE
        hint.text = getString(R.string.collage_saving)
        val name = "collage-${stamp()}"
        Thread {
            var ok = false
            try {
                val document = PdfDocument()
                val page = document.startPage(
                    PdfDocument.PageInfo.Builder(595, 842, 1).create(),
                )
                page.canvas.drawColor(Color.WHITE)
                CollageView.drawLayer(
                    page.canvas,
                    RectF(0f, 0f, 595f, 842f),
                    layer,
                )
                document.finishPage(page)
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
                    val uri = contentResolver.insert(
                        MediaStore.Downloads.EXTERNAL_CONTENT_URI,
                        values,
                    )
                    if (uri != null) {
                        contentResolver.openOutputStream(uri)?.use { document.writeTo(it) }
                        values.clear()
                        values.put(MediaStore.Downloads.IS_PENDING, 0)
                        contentResolver.update(uri, values, null, null)
                        ok = true
                    }
                } else {
                    val dir = File(
                        Environment.getExternalStoragePublicDirectory(
                            Environment.DIRECTORY_DOWNLOADS,
                        ),
                        "Necromant",
                    ).apply { mkdirs() }
                    val file = File(dir, "$name.pdf")
                    FileOutputStream(file).use { document.writeTo(it) }
                    android.media.MediaScannerConnection.scanFile(
                        this,
                        arrayOf(file.absolutePath),
                        arrayOf("application/pdf"),
                        null,
                    )
                    ok = true
                }
                document.close()
            } catch (e: Exception) {
                ok = false
            }
            runOnUiThread {
                busy = false
                refreshHint()
                toast(
                    getString(
                        if (ok) R.string.collage_saved_pdf else R.string.collage_save_failed,
                    ),
                )
            }
        }.start()
    }

    /** Android 8 and 9 write into the public folders only with the old storage permission. */
    private fun legacyWritable(action: String): Boolean {
        if (Build.VERSION.SDK_INT >= 29) return true
        if (checkSelfPermission(android.Manifest.permission.WRITE_EXTERNAL_STORAGE) ==
            android.content.pm.PackageManager.PERMISSION_GRANTED
        ) {
            return true
        }
        pendingSave = action
        requestPermissions(
            arrayOf(android.Manifest.permission.WRITE_EXTERNAL_STORAGE),
            askStorage,
        )
        return false
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != askStorage) return
        val action = pendingSave
        pendingSave = null
        if (grantResults.firstOrNull() != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            toast(getString(R.string.collage_save_failed))
            return
        }
        when (action) {
            "gallery" -> saveGallery()
            "pdf" -> savePdf()
        }
    }

    private fun ready(): Boolean {
        if (busy) return false
        if (collage.photos.isEmpty()) {
            toast(getString(R.string.collage_empty))
            return false
        }
        return true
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
