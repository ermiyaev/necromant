package ru.necromant.print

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
import android.util.Size
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.widget.FrameLayout
import android.widget.TextView
import android.widget.Toast
import java.io.File
import java.io.FileOutputStream
import java.io.InputStream
import kotlin.math.abs
import kotlin.math.max

/**
 * The document camera: shoot page after page, then straighten each one by its
 * four corners and clean it up. Pictures can also come from the gallery, many
 * at once. The finished pages go to the print screen as one queue.
 */
class ScanActivity : Activity() {
    private val askCamera = 81
    private val openGallery = 82
    private val maxPages = 30

    private lateinit var preview: TextureView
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

    private var manager: CameraManager? = null
    private var device: CameraDevice? = null
    private var session: CameraCaptureSession? = null
    private var reader: ImageReader? = null
    private var cameraId: String? = null
    private var sensorOrientation = 0
    private var previewSize: Size? = null
    private var flashMode = 0
    private var flashAvailable = false
    private var focusMode: Int? = null
    private var backIds: List<String> = emptyList()
    private var requestedId: String? = null
    private var taking = false
    private var detectToken = 0
    /** Degrees to turn the captured JPEG; set at the moment of the shot. */
    private var captureTurn = 0
    /** Extra quarter-turns chosen by the person and remembered per camera. */
    private var turnOffset = 0
    private var shutterPool: SoundPool? = null
    private var shutterId = 0
    private var background: HandlerThread? = null
    private var handler: Handler? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        // Keep the orientation the person came in with: turning the phone
        // mid-scan moves every control under the finger and causes mistakes.
        requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LOCKED
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_scan)

        preview = findViewById(R.id.cameraPreview)
        cameraPane = findViewById(R.id.cameraPane)
        cropPane = findViewById(R.id.cropPane)
        cropView = findViewById(R.id.cropView)
        flashButton = findViewById(R.id.flashMode)
        shotCount = findViewById(R.id.shotCount)
        finishButton = findViewById(R.id.scanFinish)
        pageLabel = findViewById(R.id.pageLabel)
        nextButton = findViewById(R.id.nextPage)

        background = HandlerThread("scan-camera").also { it.start() }
        handler = Handler(background!!.looper)
        manager = getSystemService(CameraManager::class.java)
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
        findViewById<TextView>(R.id.cameraSwitch).setOnClickListener { cycleCamera() }
        findViewById<TextView>(R.id.cameraTurn).setOnClickListener { cycleTurn() }
        findViewById<TextView>(R.id.cropBack).setOnClickListener { showCamera() }
        findViewById<TextView>(R.id.deletePage).setOnClickListener { deletePage() }
        findViewById<TextView>(R.id.prevPage).setOnClickListener {
            if (index > 0) showCrop(index - 1)
        }
        findViewById<TextView>(R.id.nextArrow).setOnClickListener { confirmPage() }
        nextButton.setOnClickListener { confirmPage() }
        findViewById<TextView>(R.id.filterColor).setOnClickListener { setFilter(0) }
        findViewById<TextView>(R.id.filterGray).setOnClickListener { setFilter(1) }
        findViewById<TextView>(R.id.filterBw).setOnClickListener { setFilter(2) }

        preview.surfaceTextureListener = object : TextureView.SurfaceTextureListener {            override fun onSurfaceTextureAvailable(surface: SurfaceTexture, width: Int, height: Int) {
                openCamera(width, height)
            }

            override fun onSurfaceTextureSizeChanged(
                surface: SurfaceTexture,
                width: Int,
                height: Int,
            ) = Unit

            override fun onSurfaceTextureDestroyed(surface: SurfaceTexture): Boolean {
                closeCamera()
                return true
            }

            override fun onSurfaceTextureUpdated(surface: SurfaceTexture) = Unit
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
        if (preview.isAvailable && cameraPane.visibility == View.VISIBLE && device == null) {
            openCamera(preview.width, preview.height)
        }
    }

    override fun onPause() {
        closeCamera()
        super.onPause()
    }

    override fun onDestroy() {
        shutterPool?.release()
        shutterPool = null
        background?.quitSafely()
        super.onDestroy()
    }

    // ---- camera -----------------------------------------------------------------

    private fun hasCamera(): Boolean =
        checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

    private fun openCamera(viewWidth: Int, viewHeight: Int) {
        if (device != null || manager == null) return
        if (!hasCamera()) {
            requestPermissions(arrayOf(Manifest.permission.CAMERA), askCamera)
            return
        }
        val cameraManager = manager ?: return
        try {
            val ids = cameraManager.cameraIdList
            fun isBack(candidate: String): Boolean = try {
                cameraManager.getCameraCharacteristics(candidate)
                    .get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_BACK
            } catch (e: Exception) {
                false
            }
            backIds = ids.filter { isBack(it) }
            // Camera "0" is the primary back camera by Android convention. Picking
            // the first back-facing id can land on an ultra-wide or a depth
            // camera on phones with several rear lenses.
            val id = requestedId?.takeIf { backIds.contains(it) }
                ?: ids.firstOrNull { it == "0" && isBack(it) }
                ?: ids.firstOrNull { candidate ->
                    isBack(candidate) && try {
                        val caps = cameraManager.getCameraCharacteristics(candidate)
                            .get(CameraCharacteristics.REQUEST_AVAILABLE_CAPABILITIES)
                            ?: intArrayOf()
                        caps.contains(
                            CameraCharacteristics.REQUEST_AVAILABLE_CAPABILITIES_LOGICAL_MULTI_CAMERA,
                        )
                    } catch (e: Exception) {
                        false
                    }
                }
                ?: ids.firstOrNull { isBack(it) }
                ?: run {
                    toast(getString(R.string.scan_camera_failed))
                    return
                }
            cameraId = id
            turnOffset = Prefs.cameraTurn(this, id)
            val traits = cameraManager.getCameraCharacteristics(id)
            sensorOrientation = traits.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 0
            flashAvailable = traits.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true
            val focal = traits.get(CameraCharacteristics.LENS_INFO_AVAILABLE_FOCAL_LENGTHS)
                ?.firstOrNull()
            findViewById<TextView>(R.id.cameraSwitch).text = if (focal != null) {
                "Камера $id · " + String.format(java.util.Locale.US, "%.1f", focal) + " мм"
            } else {
                "Камера $id"
            }
            val map = traits.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
                ?: return
            val preview = choosePreview(
                map.getOutputSizes(SurfaceTexture::class.java) ?: arrayOf(),
                viewWidth,
                viewHeight,
            ) ?: return
            val still = chooseStill(map.getOutputSizes(ImageFormat.JPEG) ?: arrayOf()) ?: return
            previewSize = preview
            val afModes = traits.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES)
                ?: intArrayOf()
            focusMode = when {
                afModes.contains(CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE) ->
                    CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE
                afModes.contains(CaptureRequest.CONTROL_AF_MODE_AUTO) ->
                    CaptureRequest.CONTROL_AF_MODE_AUTO
                else -> null
            }
            android.util.Log.i(
                "Scan",
                "camera=$id preview=${preview.width}x${preview.height} " +
                    "still=${still.width}x${still.height} sensor=$sensorOrientation",
            )
            this.preview.surfaceTexture?.setDefaultBufferSize(preview.width, preview.height)
            val surface = Surface(this.preview.surfaceTexture)
            reader?.close()
            reader = ImageReader.newInstance(still.width, still.height, ImageFormat.JPEG, 2).apply {
                setOnImageAvailableListener({ source -> onJpeg(source) }, handler)
            }
            cameraManager.openCamera(id, object : CameraDevice.StateCallback() {
                override fun onOpened(camera: CameraDevice) {
                    device = camera
                    startSession(camera, surface)
                }

                override fun onDisconnected(camera: CameraDevice) {
                    camera.close()
                    device = null
                }

                override fun onError(camera: CameraDevice, error: Int) {
                    camera.close()
                    device = null
                    runOnUiThread { toast(getString(R.string.scan_camera_failed)) }
                }
            }, handler)
        } catch (e: Exception) {
            toast(getString(R.string.scan_camera_failed))
        }
    }

    private fun startSession(camera: CameraDevice, surface: Surface) {
        val still = reader?.surface ?: return
        try {
            camera.createCaptureSession(
                listOf(surface, still),
                object : CameraCaptureSession.StateCallback() {
                    override fun onConfigured(configured: CameraCaptureSession) {
                        session = configured
                        try {
                            val request = camera.createCaptureRequest(
                                CameraDevice.TEMPLATE_PREVIEW,
                            ).apply {
                                addTarget(surface)
                                applyFlash(this)
                                focusMode?.let { set(CaptureRequest.CONTROL_AF_MODE, it) }
                            }
                            configured.setRepeatingRequest(request.build(), null, handler)
                            runOnUiThread { configureTransform(preview.width, preview.height) }
                        } catch (e: Exception) {
                            // The preview stays black; taking a picture still works.
                        }
                    }

                    override fun onConfigureFailed(configured: CameraCaptureSession) {
                        runOnUiThread { toast(getString(R.string.scan_camera_failed)) }
                    }
                },
                handler,
            )
        } catch (e: Exception) {
            toast(getString(R.string.scan_camera_failed))
        }
    }

    private fun applyFlash(request: CaptureRequest.Builder) {
        request.set(
            CaptureRequest.CONTROL_AE_MODE,
            if (flashMode == 1) {
                CaptureRequest.CONTROL_AE_MODE_ON_ALWAYS_FLASH
            } else {
                CaptureRequest.CONTROL_AE_MODE_ON
            },
        )
        request.set(
            CaptureRequest.FLASH_MODE,
            if (flashMode == 2) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF,
        )
    }

    private fun shoot() {
        val camera = device ?: return
        val session = session ?: return
        if (taking) return
        taking = true
        captureTurn = netTurn()
        // A short system haptic: the finger knows the frame was taken before
        // the eye finds the counter.
        val feedback = if (Build.VERSION.SDK_INT >= 30) {
            HapticFeedbackConstants.CONFIRM
        } else {
            HapticFeedbackConstants.VIRTUAL_KEY
        }
        preview.performHapticFeedback(feedback)
        try {
            val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE).apply {
                addTarget(reader?.surface ?: return)
                applyFlash(this)
                focusMode?.let { set(CaptureRequest.CONTROL_AF_MODE, it) }
                // Turn the bitmap ourselves: some phones both rotate the JPEG
                // and write the same angle into EXIF, which turned the page a
                // second time. Zero here, one exact turn in onJpeg.
                set(CaptureRequest.JPEG_ORIENTATION, 0)
            }
            session.capture(request.build(), null, handler)
        } catch (e: Exception) {
            taking = false
            toast(getString(R.string.scan_camera_failed))
        }
    }

    private fun onJpeg(source: ImageReader) {
        val image = try {
            source.acquireLatestImage()
        } catch (e: Exception) {
            null
        } ?: return
        try {
            val buffer = image.planes[0].buffer
            val bytes = ByteArray(buffer.remaining())
            buffer.get(bytes)
            val raw = File(cacheDir, "scan-raw-${System.currentTimeMillis()}.jpg")
            raw.writeBytes(bytes)
            val page = normalizeFile(raw, captureTurn)
            raw.delete()
            runOnUiThread {
                taking = false
                if (page != null) {
                    addPage(page)
                    shutterPool?.play(shutterId, 0.8f, 0.8f, 1, 0, 1f)
                }
            }
        } catch (e: Exception) {
            runOnUiThread { taking = false }
        } finally {
            image.close()
        }
    }

    /** The one quarter-turn applied to both the preview and the saved page. */
    private fun netTurn(): Int = ((360 - jpegOrientation()) + turnOffset) % 360

    private fun jpegOrientation(): Int {        val rotation = when (windowManager.defaultDisplay.rotation) {
            Surface.ROTATION_90 -> 90
            Surface.ROTATION_180 -> 180
            Surface.ROTATION_270 -> 270
            else -> 0
        }
        val facing = try {
            manager?.getCameraCharacteristics(cameraId!!)
                ?.get(CameraCharacteristics.LENS_FACING)
        } catch (e: Exception) {
            null
        }
        return if (facing == CameraCharacteristics.LENS_FACING_FRONT) {
            (sensorOrientation + rotation) % 360
        } else {
            (sensorOrientation - rotation + 360) % 360
        }
    }

    private fun configureTransform(viewWidth: Int, viewHeight: Int) {
        val size = previewSize ?: return
        val relative = netTurn()

        // The preview window keeps the paper shape of the screen: 3:4 in
        // portrait, 4:3 in landscape. The camera stream is 4:3; the transform
        // below centre-crops it, so a portrait scan is upright and fills the
        // height instead of becoming a thin strip.
        val parent = preview.parent as? View
        if (parent != null && parent.width > 0 && parent.height > 0) {
            val portrait = parent.height >= parent.width
            val aspect = if (portrait) 3f / 4f else 4f / 3f
            var w = parent.width
            var h = (w / aspect).toInt()
            if (h > parent.height) {
                h = parent.height
                w = (h * aspect).toInt()
            }
            val lp = preview.layoutParams as? FrameLayout.LayoutParams
            if (lp != null && (lp.width != w || lp.height != h)) {
                lp.width = w
                lp.height = h
                lp.gravity = Gravity.CENTER
                preview.layoutParams = lp
                preview.post { configureTransform(w, h) }
                return
            }
            transform(w, h, size, relative)
            return
        }
        transform(viewWidth, viewHeight, size, relative)
    }

    private fun transform(
        viewWidth: Int,
        viewHeight: Int,
        size: Size,
        relative: Int,
    ) {
        // The buffer is 4:3 landscape; when the page is shown in portrait the
        // rectangle it occupies is the same buffer turned a quarter. Using the
        // unswapped size here stretched the picture vertically.
        val quarter = relative == 90 || relative == 270
        val bufW = if (quarter) size.height.toFloat() else size.width.toFloat()
        val bufH = if (quarter) size.width.toFloat() else size.height.toFloat()
        val cx = viewWidth / 2f
        val cy = viewHeight / 2f
        val matrix = Matrix()
        val viewRect = RectF(0f, 0f, viewWidth.toFloat(), viewHeight.toFloat())
        val bufferRect = RectF(0f, 0f, bufW, bufH)
        bufferRect.offset(cx - bufferRect.centerX(), cy - bufferRect.centerY())
        matrix.setRectToRect(viewRect, bufferRect, Matrix.ScaleToFit.FILL)
        val scale = max(viewWidth.toFloat() / bufW, viewHeight.toFloat() / bufH)
        matrix.postScale(scale, scale, cx, cy)
        matrix.postRotate(relative.toFloat(), cx, cy)
        preview.setTransform(matrix)
    }

    private fun closeCamera() {
        try {
            session?.close()
        } catch (e: Exception) {
            // already closed
        }
        session = null
        try {
            device?.close()
        } catch (e: Exception) {
            // already closed
        }
        device = null
        reader?.close()
        reader = null
        taking = false
    }

    /** Switch between the rear lenses and show which one is open. */
    private fun cycleCamera() {
        if (backIds.size <= 1) {
            toast("Другая камера не найдена")
            return
        }
        val current = backIds.indexOf(cameraId)
        requestedId = backIds[(current + 1) % backIds.size]
        closeCamera()
        preview.post {
            if (preview.isAvailable && cameraPane.visibility == View.VISIBLE) {
                openCamera(preview.width, preview.height)
            }
        }
    }

    /** Turn the preview and the still by another quarter; remembered per camera. */
    private fun cycleTurn() {
        turnOffset = (turnOffset + 90) % 360
        cameraId?.let { Prefs.setCameraTurn(this, it, turnOffset) }
        if (preview.isAvailable) configureTransform(preview.width, preview.height)
    }

    private fun cycleFlash() {        if (!flashAvailable) {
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
        val camera = device ?: return
        val session = session ?: return
        try {
            val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                addTarget(Surface(preview.surfaceTexture))
                applyFlash(this)
                focusMode?.let { set(CaptureRequest.CONTROL_AF_MODE, it) }
            }
            session.setRepeatingRequest(request.build(), null, handler)
        } catch (e: Exception) {
            // the next capture still uses the chosen mode
        }
    }

    private fun choosePreview(sizes: Array<Size>, w: Int, h: Int): Size? {
        if (sizes.isEmpty()) return null
        // The document is the subject: a 4:3 stream has the same shape as the
        // still capture and the least distortion. The view crops it.
        val fourThree = sizes.filter {
            it.width <= 1920 && it.height <= 1920 &&
                abs(it.width.toFloat() / it.height - 4f / 3f) < 0.06f
        }
        if (fourThree.isNotEmpty()) return fourThree.maxByOrNull { it.width * it.height }
        return sizes.filter { it.width <= 1920 && it.height <= 1920 }
            .minByOrNull { abs(it.width.toFloat() / it.height - 4f / 3f) }
            ?: sizes.minByOrNull { it.width * it.height }
    }

    private fun chooseStill(sizes: Array<Size>): Size? {
        if (sizes.isEmpty()) return null
        return sizes.filter { it.width in 1200..2600 && it.height in 900..2600 }
            .minByOrNull { abs(it.width.toFloat() / it.height - 4f / 3f) }
            ?: sizes.filter { it.width <= 2600 }.maxByOrNull { it.width * it.height }
            ?: sizes.maxByOrNull { it.width * it.height }
    }

    // ---- pages and crop ---------------------------------------------------------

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
            toast("Не больше $maxPages страниц")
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
        val bitmap = decodeRotated(pages[index], 1800) ?: run {
            toast(getString(R.string.scan_import_failed))
            return
        }
        val old = cropView.bitmap
        cropView.bitmap = bitmap
        if (old != null && old !== bitmap) old.recycle()
        detectEdges(bitmap)
        cameraPane.visibility = View.GONE
        cropPane.visibility = View.VISIBLE
        closeCamera()
        updateCropUi()
    }

    /**
     * Ask the Rust detector where the sheet is. The frame follows while the
     * person has not touched it; a failure simply leaves the inset frame.
     */
    private fun detectEdges(bitmap: Bitmap) {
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
                if (token == detectToken && !cropView.userTouched && cropView.bitmap === bitmap) {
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
        if (preview.isAvailable && device == null) {
            openCamera(preview.width, preview.height)
        }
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
            FileOutputStream(file).use { page.compress(Bitmap.CompressFormat.JPEG, 92, it) }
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
        styleFilter(color, mode == 0)
        styleFilter(gray, mode == 1)
        styleFilter(bw, mode == 2)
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
        val sample = sampleFor(bounds.outWidth, bounds.outHeight, 2000)
        val options = BitmapFactory.Options().apply { inSampleSize = sample }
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
        val sample = sampleFor(bounds.outWidth, bounds.outHeight, 2000)
        val options = BitmapFactory.Options().apply { inSampleSize = sample }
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
            upright.compress(Bitmap.CompressFormat.JPEG, 92, it)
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
        val options = BitmapFactory.Options().apply { inSampleSize = sample }
        return try {
            BitmapFactory.decodeFile(file.absolutePath, options)
        } catch (e: Exception) {
            null
        }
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
        open(uri)?.use { exifRotation(ExifInterface(it)) } ?: 0
    } catch (e: Exception) {
        0
    }

    private fun exifRotation(file: File): Int = try {
        file.inputStream().use { exifRotation(ExifInterface(it)) }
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
            if (preview.isAvailable) openCamera(preview.width, preview.height)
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
