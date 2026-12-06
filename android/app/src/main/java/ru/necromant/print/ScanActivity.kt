package ru.necromant.print

import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageCapture
import androidx.camera.core.ImageCaptureException
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.graphics.RectF
import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.ExifInterface
import android.media.ImageReader
import android.media.SoundPool
import android.net.Uri
import android.os.Bundle
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Size
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.OrientationEventListener
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.widget.FrameLayout
import android.widget.TextView
import android.widget.Toast
import java.io.File
import java.io.FileOutputStream
import java.io.InputStream
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import kotlin.math.abs
import kotlin.math.atan
import kotlin.math.max

/**
 * The document camera: shoot page after page, then straighten each one by its
 * four corners and clean it up. Pictures can also come from the gallery, many
 * at once. The finished pages go to the print screen as one queue.
 */
class ScanActivity : androidx.activity.ComponentActivity() {
    private val askCamera = 81
    private val openGallery = 82
    private val maxPages = 30

    private lateinit var preview: PreviewView
    private lateinit var cameraPane: View
    private lateinit var cropPane: View
    private lateinit var cropView: ScanCropView
    private lateinit var flashButton: TextView
    private lateinit var shotCount: TextView
    private lateinit var finishButton: TextView
    private lateinit var pageLabel: TextView
    private lateinit var nextButton: TextView

    /** Pages as shot, already turned upright; cropped results live beside them. */
    private val pages = mutableListOf<File>()
    private val results = mutableListOf<File?>()
    private var index = 0

    private var camera: ProcessCameraProvider? = null
    private var activeCamera: androidx.camera.core.Camera? = null
    private var imageCapture: ImageCapture? = null
    private var flashMode = 0
    private var flashAvailable = false
    private var taking = false
    private var detectToken = 0
    private var previewToken = 0
    private var shutterPool: SoundPool? = null
    private var shutterId = 0

    override fun attachBaseContext(newBase: android.content.Context) {
        super.attachBaseContext(Lang.wrap(newBase))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        // Keep the orientation the person came in with: turning the phone
        // mid-scan moves every control under the finger and causes mistakes.
        requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LOCKED
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_scan)

        preview = findViewById(R.id.cameraPreview)
        // The whole frame, never stretched and never cropped to fill: the
        // picture keeps the camera's own shape and is letterboxed instead.
        preview.scaleType = PreviewView.ScaleType.FIT_CENTER
        cameraPane = findViewById(R.id.cameraPane)
        cropPane = findViewById(R.id.cropPane)
        cropView = findViewById(R.id.cropView)
        flashButton = findViewById(R.id.flashMode)
        shotCount = findViewById(R.id.shotCount)
        finishButton = findViewById(R.id.scanFinish)
        pageLabel = findViewById(R.id.pageLabel)
        nextButton = findViewById(R.id.nextPage)

        // A soft two-note chime after a page is saved: the screen may be busy
        // with the next aim, and the shutter click is the only confirmation.
        shutterPool = SoundPool.Builder().setMaxStreams(2).build()
        shutterId = shutterPool?.load(this, R.raw.shutter, 1) ?: 0
        findViewById<TextView>(R.id.scanBack).setOnClickListener { finish() }
        findViewById<TextView>(R.id.scanGallery).setOnClickListener { pickFromGallery() }
        findViewById<View>(R.id.shutter).setOnClickListener { shoot() }
        finishButton.setOnClickListener {
            if (pages.isNotEmpty()) showCrop(0)
        }
        findViewById<TextView>(R.id.flashMode).setOnClickListener { cycleFlash() }
        findViewById<TextView>(R.id.cropBack).setOnClickListener { showCamera() }
        findViewById<TextView>(R.id.deletePage).setOnClickListener { deletePage() }
        findViewById<View>(R.id.prevPage).setOnClickListener {
            if (index > 0) showCrop(index - 1)
        }
        findViewById<View>(R.id.nextArrow).setOnClickListener { confirmPage() }
        nextButton.setOnClickListener { confirmPage() }
        findViewById<TextView>(R.id.filterColor).setOnClickListener { setFilter(0) }
        findViewById<TextView>(R.id.filterGray).setOnClickListener { setFilter(1) }
        findViewById<TextView>(R.id.filterBw).setOnClickListener { setFilter(2) }
        findViewById<TextView>(R.id.filterLight).setOnClickListener { setFilter(3) }
        findViewById<TextView>(R.id.filterShadows).setOnClickListener { setFilter(4) }
        findViewById<TextView>(R.id.filterInk).setOnClickListener { setFilter(5) }
        findViewById<TextView>(R.id.autoCrop).setOnClickListener {
            cropView.bitmap?.let { detectEdges(it, force = true) }
        }
        findViewById<TextView>(R.id.turnCrop).setOnClickListener {
            cropView.turnQuarter()
            cropView.postDelayed({ cropView.bitmap?.let { detectEdges(it, force = true) } }, 120)
        }

        if (resources.configuration.smallestScreenWidthDp >= 600) {
            // Tablet: two 200 dp buttons around the shutter, not two half-screen bars.
            val density = resources.displayMetrics.density
            for (id in intArrayOf(R.id.scanGallery, R.id.scanFinish)) {
                val view = findViewById<View>(id)
                val params = view.layoutParams as android.widget.LinearLayout.LayoutParams
                params.width = (200 * density).toInt()
                params.weight = 0f
                view.layoutParams = params
            }
            val next = findViewById<View>(R.id.nextPage)
            val nextParams = next.layoutParams as android.widget.LinearLayout.LayoutParams
            nextParams.width = (320 * density).toInt()
            nextParams.weight = 0f
            next.layoutParams = nextParams
        }
        updateCounts()
    }

    override fun onResume() {
        super.onResume()
        if (cameraPane.visibility == View.VISIBLE) openCamera()
    }

    override fun onPause() {
        closeCamera()
        super.onPause()
    }

    override fun onDestroy() {
        shutterPool?.release()
        shutterPool = null
        super.onDestroy()
    }

    // ---- camera -----------------------------------------------------------------

    private fun hasCamera(): Boolean =
        // checkSelfPermission arrived in Android 6; before that the camera
        // permission is granted at install time and there is nothing to ask.
        if (android.os.Build.VERSION.SDK_INT < 23) {
            true
        } else {
            checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
        }

    /**
     * Preview and still both come from CameraX, the documented camera path.
     * It decides the picture's shape and its rotation itself and hands over a
     * JPEG that is already upright; our own Camera2 arithmetic kept getting
     * both wrong on this phone: a squashed viewfinder and a page turned by a
     * quarter whoever held the phone.
     */
    private fun openCamera() {
        if (camera != null) return
        if (!hasCamera()) {
            if (android.os.Build.VERSION.SDK_INT >= 23) {
                requestPermissions(arrayOf(Manifest.permission.CAMERA), askCamera)
            }
            return
        }
        val future = ProcessCameraProvider.getInstance(this)
        future.addListener({
            try {
                val provider = future.get()
                provider.unbindAll()
                val previewUseCase = Preview.Builder()
                    .setTargetRotation(Surface.ROTATION_0)
                    .build()
                previewUseCase.setSurfaceProvider(preview.surfaceProvider)
                val capture = ImageCapture.Builder()
                    .setCaptureMode(ImageCapture.CAPTURE_MODE_MAXIMIZE_QUALITY)
                    .setTargetRotation(Surface.ROTATION_0)
                    .build()
                val bound = provider.bindToLifecycle(
                    this,
                    CameraSelector.DEFAULT_BACK_CAMERA,
                    previewUseCase,
                    capture,
                )
                camera = provider
                activeCamera = bound
                imageCapture = capture
                flashAvailable = bound.cameraInfo.hasFlashUnit()
                applyFlash()
            } catch (e: Exception) {
                toast(getString(R.string.scan_camera_failed))
            }
        }, ContextCompat.getMainExecutor(this))
    }

    private fun applyFlash() {
        val capture = imageCapture
        if (capture != null) {
            capture.flashMode = if (flashMode == 1) {
                ImageCapture.FLASH_MODE_ON
            } else {
                ImageCapture.FLASH_MODE_OFF
            }
        }
        try {
            activeCamera?.cameraControl?.enableTorch(flashMode == 2)
        } catch (e: Exception) {
            // a camera without a torch simply ignores this
        }
    }

    private fun cycleFlash() {
        if (!flashAvailable) {
            toast(getString(R.string.scan_flash_off))
            return
        }
        flashMode = (flashMode + 1) % 3
        flashButton.text = getString(
            when (flashMode) {
                1 -> R.string.scan_flash
                2 -> R.string.scan_torch
                else -> R.string.scan_flash_off
            },
        )
        applyFlash()
    }

    private fun shoot() {
        val capture = imageCapture ?: return
        if (taking) return
        taking = true
        preview.performHapticFeedback(
            HapticFeedbackConstants.VIRTUAL_KEY,
        )
        shutterPool?.play(shutterId, 0.8f, 0.8f, 1, 0, 1f)
        val raw = File(cacheDir, "scan-raw-${System.currentTimeMillis()}.jpg")
        val options = ImageCapture.OutputFileOptions.Builder(raw).build()
        capture.takePicture(
            options,
            ContextCompat.getMainExecutor(this),
            object : ImageCapture.OnImageSavedCallback {
                override fun onImageSaved(results: ImageCapture.OutputFileResults) {
                    // CameraX writes the angle into EXIF and may keep the pixels
                    // landscape, so the rotation has to be read from the file.
                    // Passing 0 here left every page lying on its side.
                    val page = normalizeFile(raw, null)
                    raw.delete()
                    taking = false
                    if (page != null) {
                        addPage(page)
                    } else {
                        toast(getString(R.string.scan_import_failed))
                    }
                }

                override fun onError(error: ImageCaptureException) {
                    taking = false
                    raw.delete()
                    toast(getString(R.string.scan_camera_failed))
                }
            },
        )
    }

    private fun closeCamera() {
        camera?.unbindAll()
        camera = null
        activeCamera = null
        imageCapture = null
        taking = false
    }

    private fun pickFromGallery() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "image/*"
            putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        }
        startActivityForResult(intent, openGallery)
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != openGallery || resultCode != RESULT_OK) return
        val picked = mutableListOf<Uri>()
        val clip = data?.clipData
        if (clip != null) {
            for (i in 0 until clip.itemCount) picked.add(clip.getItemAt(i).uri)
        }
        data?.data?.let { if (picked.isEmpty()) picked.add(it) }
        if (picked.isEmpty()) return
        shotCount.text = getString(R.string.scan_processing)
        Thread {
            val added = mutableListOf<File>()
            for (uri in picked.take(maxPages - pages.size)) {
                normalizeUri(uri)?.let { added.add(it) }
            }
            runOnUiThread {
                if (added.isEmpty()) {
                    toast(getString(R.string.scan_import_failed))
                    updateCounts()
                    return@runOnUiThread
                }
                added.forEach {
                    pages.add(it)
                    results.add(null)
                }
                updateCounts()
                showCrop(pages.size - added.size)
            }
        }.start()
    }

    private fun addPage(file: File) {
        if (pages.size >= maxPages) {
            file.delete()
            toast(getString(R.string.scan_limit, maxPages))
            return
        }
        pages.add(file)
        results.add(null)
        updateCounts()
    }

    private fun deletePage() {
        if (pages.isEmpty()) return
        pages.removeAt(index).delete()
        results.removeAt(index)?.delete()
        if (pages.isEmpty()) {
            showCamera()
            updateCounts()
            return
        }
        showCrop(index.coerceAtMost(pages.lastIndex))
        updateCounts()
    }

    private fun showCrop(i: Int) {
        if (pages.isEmpty()) return
        index = i.coerceIn(0, pages.lastIndex)
        val decoded = decodeRotated(pages[index], pageSide()) ?: run {
            toast(getString(R.string.scan_import_failed))
            return
        }
        // The page is shown exactly as captured. Turning it by itself here
        // looked like the app had rotated the photo by another quarter.
        val bitmap = decoded
        val old = cropView.bitmap
        cropView.bitmap = bitmap
        showPageSize(bitmap)
        if (old != null && old !== bitmap) old.recycle()
        detectEdges(bitmap)
        cameraPane.visibility = View.GONE
        cropPane.visibility = View.VISIBLE
        closeCamera()
        updateCropUi()
    }

    private fun rotateQuarter(source: Bitmap): Bitmap? = try {
        Bitmap.createBitmap(
            source,
            0,
            0,
            source.width,
            source.height,
            Matrix().apply { postRotate(90f) },
            true,
        )
    } catch (e: Exception) {
        null
    }

    /**
     * Ask the Rust detector where the sheet is. The frame follows while the
     * person has not touched it; a failure simply leaves the inset frame.
     */
    private fun detectEdges(bitmap: Bitmap, force: Boolean = false) {
        val token = ++detectToken
        Thread {
            val corners = try {
                val longest = max(bitmap.width, bitmap.height)
                val scale = 640f / longest
                val w = if (scale < 1f) (bitmap.width * scale).toInt().coerceAtLeast(1) else bitmap.width
                val h = if (scale < 1f) (bitmap.height * scale).toInt().coerceAtLeast(1) else bitmap.height
                val small = if (w != bitmap.width || h != bitmap.height) {
                    Bitmap.createScaledBitmap(bitmap, w, h, true)
                } else {
                    bitmap
                }
                val pixels = IntArray(w * h)
                small.getPixels(pixels, 0, w, 0, 0, w, h)
                if (small !== bitmap) small.recycle()
                val gray = ByteArray(w * h)
                for (i in pixels.indices) {
                    val c = pixels[i]
                    gray[i] = ((((c shr 16) and 0xff) * 77 +
                        ((c shr 8) and 0xff) * 151 +
                        (c and 0xff) * 28) shr 8).toByte()
                }
                Core.nativeDetectCorners(w, h, gray)
            } catch (e: Throwable) {
                FloatArray(0)
            }
            if (corners.size != 8) return@Thread
            runOnUiThread {
                if (token == detectToken && (force || !cropView.userTouched) && cropView.bitmap === bitmap) {
                    cropView.setQuad(corners)
                }
            }
        }.start()
    }

    private fun showCamera() {
        cropPane.visibility = View.GONE
        cameraPane.visibility = View.VISIBLE
        val old = cropView.bitmap
        cropView.bitmap = null
        old?.recycle()
        updateCounts()
        openCamera()
    }

    private fun confirmPage() {
        val bitmap = cropView.bitmap ?: return
        val page = try {
            cropView.crop()
        } catch (e: Exception) {
            null
        }
        if (page == null) {
            toast(getString(R.string.scan_import_failed))
            return
        }
        val file = File(cacheDir, "scan-${System.currentTimeMillis()}-$index.jpg")
        try {
            FileOutputStream(file).use { page.compress(Bitmap.CompressFormat.JPEG, 95, it) }
        } catch (e: Exception) {
            toast(getString(R.string.scan_import_failed))
            page.recycle()
            return
        }
        page.recycle()
        results[index]?.delete()
        results[index] = file
        if (index < pages.lastIndex) {
            showCrop(index + 1)
        } else {
            finishScan()
        }
    }

    private fun finishScan() {
        val files = results.filterNotNull().filter { it.exists() }
        if (files.isEmpty()) {
            toast(getString(R.string.scan_import_failed))
            return
        }
        val uris = ArrayList<Uri>(files.map { Uri.fromFile(it) })
        val intent = Intent(this, PrintActivity::class.java).apply {
            putParcelableArrayListExtra("uris", uris)
            data = uris.first()
            putExtra("mime", "image/jpeg")
        }
        startActivity(intent)
        // Stay in the scanner: «Назад» on the print screen returns here, so the
        // frame and the filter can still be changed.
    }

    private fun setFilter(mode: Int) {
        cropView.filter = mode
        val color = findViewById<TextView>(R.id.filterColor)
        val gray = findViewById<TextView>(R.id.filterGray)
        val bw = findViewById<TextView>(R.id.filterBw)
        val light = findViewById<TextView>(R.id.filterLight)
        val shadows = findViewById<TextView>(R.id.filterShadows)
        val ink = findViewById<TextView>(R.id.filterInk)
        styleFilter(color, mode == 0)
        styleFilter(gray, mode == 1)
        styleFilter(bw, mode == 2)
        styleFilter(light, mode == 3)
        styleFilter(shadows, mode == 4)
        styleFilter(ink, mode == 5)
        buildPreview()
    }

    /**
     * The filter is shown on the real pixels, on a copy small enough to be
     * quick. Choosing «Без почерка» and seeing a grey page instead of a page
     * without handwriting was worse than no preview at all.
     */
    private fun buildPreview() {
        val source = cropView.bitmap ?: return
        val token = ++previewToken
        Thread {
            val longest = max(source.width, source.height)
            val scale = 720f / longest
            val small = if (scale < 1f) {
                Bitmap.createScaledBitmap(
                    source,
                    (source.width * scale).toInt().coerceAtLeast(1),
                    (source.height * scale).toInt().coerceAtLeast(1),
                    true,
                )
            } else {
                null
            }
            // Filter the small copy, not the full page: the same result, a
            // fraction of the work while a finger taps through the filters.
            val output = cropView.filteredCopy(small ?: source)
            if (small != null) small.recycle()
            val result = if (small != null && output != null && output !== small) {
                output
            } else {
                output
            }
            runOnUiThread {
                if (token != previewToken) {
                    result?.recycle()
                    return@runOnUiThread
                }
                cropView.setPreview(result)
            }
        }.start()
    }

    private fun styleFilter(button: TextView, on: Boolean) {
        button.setBackgroundResource(
            if (on) R.drawable.pill_accent else R.drawable.pill_outline,
        )
        button.setTextColor(
            if (on) {
                attrColor(R.attr.onAccent)
            } else {
                attrColor(R.attr.accent)
            },
        )
    }

    private fun attrColor(attr: Int): Int {
        val values = obtainStyledAttributes(intArrayOf(attr))
        return try {
            values.getColor(0, 0xFFFFFFFF.toInt())
        } finally {
            values.recycle()
        }
    }

    /** The real pixels of the page: the one number that says whether a soft
     *  scan is the source's fault or ours. */
    private fun showPageSize(bitmap: android.graphics.Bitmap?) {
        val hint = findViewById<TextView>(R.id.cropHint)
        hint.text = if (bitmap == null) {
            getString(R.string.scan_crop_hint)
        } else {
            "${getString(R.string.scan_crop_hint)} · ${bitmap.width}×${bitmap.height}"
        }
    }

    private fun updateCropUi() {
        pageLabel.text = getString(R.string.scan_page, index + 1, pages.size)
        nextButton.text = getString(
            if (index == pages.lastIndex) R.string.scan_done else R.string.scan_next,
        )
        findViewById<View>(R.id.prevPage).alpha = if (index > 0) 1f else 0.35f
        setFilter(cropView.filter)
    }

    private fun updateCounts() {
        shotCount.text = getString(R.string.scan_shot_count, pages.size)
        finishButton.alpha = if (pages.isEmpty()) 0.4f else 1f
    }

    // ---- images -----------------------------------------------------------------

    private fun normalizeUri(uri: Uri): File? = try {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        open(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
        val sample = sampleFor(bounds.outWidth, bounds.outHeight, photoSide())
        val options = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = scanConfig()
        }
        val bitmap = open(uri)?.use { BitmapFactory.decodeStream(it, null, options) }
            ?: return null
        val rotation = exifRotation(uri)
        saveNormalized(bitmap, rotation)
    } catch (e: Exception) {
        null
    }

    private fun normalizeFile(file: File, turn: Int? = null): File? = try {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.absolutePath, bounds)
        val sample = sampleFor(bounds.outWidth, bounds.outHeight, photoSide())
        val options = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = scanConfig()
        }
        val bitmap = BitmapFactory.decodeFile(file.absolutePath, options) ?: return null
        val rotation = turn ?: exifRotation(file)
        saveNormalized(bitmap, rotation, cropToScreen = turn != null)
    } catch (e: Exception) {
        null
    }

    private fun saveNormalized(
        bitmap: Bitmap,
        rotation: Int,
        cropToScreen: Boolean = false,
    ): File {
        var upright = if (rotation == 0) {
            bitmap
        } else {
            val matrix = Matrix().apply { postRotate(rotation.toFloat()) }
            Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true)
        }
        if (cropToScreen) {
            val cropped = cropForScreen(upright)
            if (cropped !== upright) {
                if (upright !== bitmap) upright.recycle()
                upright = cropped
            }
        }
        val file = File(cacheDir, "scan-page-${System.currentTimeMillis()}.jpg")
        FileOutputStream(file).use {
            upright.compress(Bitmap.CompressFormat.JPEG, 95, it)
        }
        if (upright !== bitmap) upright.recycle()
        bitmap.recycle()
        return file
    }

    /** A camera page takes the shape of the preview: 3:4 upright, 4:3 sideways. */
    private fun cropForScreen(src: Bitmap): Bitmap {
        val portrait = resources.configuration.orientation == Configuration.ORIENTATION_PORTRAIT
        val target = if (portrait) 3f / 4f else 4f / 3f
        val w = src.width
        val h = src.height
        if (w <= 0 || h <= 0) return src
        val ratio = w.toFloat() / h
        if (abs(ratio - target) < 0.02f) return src
        val cw: Int
        val ch: Int
        if (ratio > target) {
            ch = h
            cw = (h * target).toInt()
        } else {
            cw = w
            ch = (w / target).toInt()
        }
        if (cw <= 0 || ch <= 0) return src
        return Bitmap.createBitmap(src, (w - cw) / 2, (h - ch) / 2, cw, ch)
    }

    private fun decodeRotated(file: File, maxSide: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.absolutePath, bounds)
        val sample = sampleFor(bounds.outWidth, bounds.outHeight, maxSide)
        val options = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = scanConfig()
        }
        return try {
            BitmapFactory.decodeFile(file.absolutePath, options)
        } catch (e: Exception) {
            null
        }
    }

    private fun bigHeap() = Runtime.getRuntime().maxMemory() >= 320L * 1024 * 1024

    // inSampleSize only halves, so a 4000 px photo asked for 3400 was decoded at
    // 2000 and a 4096 px one at 2048 — the page came out smaller than the sheet.
    // Ask for the whole frame instead: 5000 keeps every common camera photo at
    // full resolution, and the 16-bit pixel format holds the memory down on
    // phones with a small heap.
    private fun photoSide() = 5000

    private fun pageSide() = 5000

    /** The same 300 dpi sheet the printer uses: 2480 px on the long side. */
    private fun scanConfig(): Bitmap.Config =
        if (Runtime.getRuntime().maxMemory() < 192L * 1024 * 1024) {
            Bitmap.Config.RGB_565
        } else {
            Bitmap.Config.ARGB_8888
        }

    private fun sampleFor(width: Int, height: Int, maxSide: Int): Int {
        var sample = 1
        while (width / sample > maxSide || height / sample > maxSide) sample *= 2
        return sample
    }

    private fun open(uri: Uri): InputStream? = try {
        contentResolver.openInputStream(uri)
    } catch (e: Exception) {
        null
    }

    private fun exifRotation(uri: Uri): Int = try {
        if (android.os.Build.VERSION.SDK_INT >= 24) {
            open(uri)?.use { exifRotation(ExifInterface(it)) } ?: 0
        } else {
            // The stream constructor is Android 7; on 5-6 EXIF comes from a file.
            val tmp = File(cacheDir, "exif-${System.currentTimeMillis()}.tmp")
            try {
                open(uri)?.use { input -> tmp.outputStream().use { input.copyTo(it) } }
                exifRotation(tmp)
            } finally {
                tmp.delete()
            }
        }
    } catch (e: Exception) {
        0
    }

    private fun exifRotation(file: File): Int = try {
        // The path constructor is the only one that exists on Android 5-6.
        exifRotation(ExifInterface(file.absolutePath))
    } catch (e: Exception) {
        0
    }

    private fun exifRotation(exif: ExifInterface): Int = when (
        exif.getAttributeInt(
            ExifInterface.TAG_ORIENTATION,
            ExifInterface.ORIENTATION_NORMAL,
        )
    ) {
        ExifInterface.ORIENTATION_ROTATE_90 -> 90
        ExifInterface.ORIENTATION_ROTATE_180 -> 180
        ExifInterface.ORIENTATION_ROTATE_270 -> 270
        else -> 0
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != askCamera) return
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            openCamera()
        } else {
            toast(getString(R.string.scan_camera_denied))
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        if (cropPane.visibility == View.VISIBLE) {
            showCamera()
        } else {
            super.onBackPressed()
        }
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
