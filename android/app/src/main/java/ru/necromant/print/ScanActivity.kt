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
import android.os.SystemClock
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
class ScanActivity : Activity() {
    private val askCamera = 81
    private val openGallery = 82
    private val maxPages = 30

    private lateinit var preview: TextureView
    private lateinit var previewBox: FrameLayout
    private lateinit var overlay: ScanOverlayView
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
    private var mainId: String? = null
    private var sensorOrientation = 0
    private var cropRegion: android.graphics.Rect? = null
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
    private var analysisReader: ImageReader? = null
    private var analysisThread: ExecutorService? = null
    @Volatile private var analysisBusy = false
    private var lastAnalysisAt = 0L
    private var smoothQuad: FloatArray? = null
    private var stableFrames = 0
    private var lastFoundAt = 0L
    private var analysisFrames = 0
    private var foundFrames = 0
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
        previewBox = findViewById(R.id.previewBox)
        overlay = findViewById(R.id.scanOverlay)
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
        analysisThread = Executors.newSingleThreadExecutor()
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
        findViewById<TextView>(R.id.autoCrop).setOnClickListener {
            cropView.bitmap?.let { detectEdges(it, force = true) }
        }
        findViewById<TextView>(R.id.turnCrop).setOnClickListener {
            cropView.turnQuarter()
            cropView.postDelayed({ cropView.bitmap?.let { detectEdges(it, force = true) } }, 120)
        }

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
        analysisThread?.shutdownNow()
        analysisThread = null
        analysisReader?.close()
        analysisReader = null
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
            val lenses = backLenses()
            if (lenses.isEmpty()) {
                toast(getString(R.string.scan_camera_failed))
                return
            }
            for (lens in lenses) {
                android.util.Log.i(
                    "Scan",
                    "lens ${lens.id} focal=${lens.focal} fov=${lens.fov} px=${lens.pixels}",
                )
            }
            backIds = lenses.map { it.id }
            // Phones list the rear lenses as bare numbers and "0" is not always
            // the main one: on this phone it is an 8.7 mm tele that framed the
            // sheet far too tightly. A 50-90° field of view is the main lens.
            val main = lenses.firstOrNull { it.fov in 50f..90f }
                ?: lenses.firstOrNull { it.focal in 3f..7f }
                ?: lenses.first()
            mainId = main.id
            val id = requestedId?.takeIf { backIds.contains(it) } ?: main.id
            cameraId = id
            turnOffset = Prefs.cameraTurn(this, id)
            val traits = cameraManager.getCameraCharacteristics(id)
            sensorOrientation = traits.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 0
            cropRegion = traits.get(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE)
            flashAvailable = traits.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true
            val lens = lenses.firstOrNull { it.id == id }
            val name = when {
                lens == null -> "Камера $id"
                lens.fov >= 95f -> "Широкоугольная"
                lens.fov > 0f -> if (lens.fov < 46f) "Теле" else "Основная"
                lens.focal >= 7f -> "Теле"
                lens.focal in 0.1f..3.2f -> "Широкоугольная"
                else -> "Основная"
            }
            val position = if (backIds.size > 1) {
                " · ${backIds.indexOf(id) + 1}/${backIds.size}"
            } else {
                ""
            }
            findViewById<TextView>(R.id.cameraSwitch).text =
                if (lens != null && lens.focal > 0f) {
                    "$name · " + String.format(java.util.Locale.US, "%.1f", lens.focal) +
                        " мм$position"
                } else {
                    "$name$position"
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
            val analysisSize = chooseAnalysis(
                map.getOutputSizes(ImageFormat.YUV_420_888) ?: arrayOf(),
                preview,
            )
            analysisReader?.close()
            analysisReader = analysisSize?.let { chosen ->
                android.util.Log.i("Scan", "analysis=${chosen.width}x${chosen.height}")
                ImageReader.newInstance(
                    chosen.width,
                    chosen.height,
                    ImageFormat.YUV_420_888,
                    2,
                ).apply {
                    setOnImageAvailableListener({ source -> onAnalysis(source) }, handler)
                }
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
                    val retry = requestedId != null
                    requestedId = null
                    if (retry) {
                        runOnUiThread {
                            toast("Этот объектив не открылся, включил основной")
                            closeCamera()
                            this@ScanActivity.preview.post { openCamera(viewWidth, viewHeight) }
                        }
                    } else {
                        runOnUiThread { toast(getString(R.string.scan_camera_failed)) }
                    }
                }
            }, handler)
        } catch (e: Exception) {
            // A physical lens that the system does not let us open: go back to
            // the main camera instead of leaving the screen black.
            val retry = requestedId != null
            requestedId = null
            if (retry) {
                toast("Этот объектив не открылся, включил основной")
                closeCamera()
                preview.post { openCamera(viewWidth, viewHeight) }
            } else {
                toast(getString(R.string.scan_camera_failed))
            }
        }
    }

    private fun startSession(camera: CameraDevice, surface: Surface) {
        val still = reader?.surface ?: return
        val surfaces = listOfNotNull(surface, still, analysisReader?.surface)
        try {
            camera.createCaptureSession(
                surfaces,
                object : CameraCaptureSession.StateCallback() {
                    override fun onConfigured(configured: CameraCaptureSession) {
                        session = configured
                        try {
                            val request = camera.createCaptureRequest(
                                CameraDevice.TEMPLATE_PREVIEW,
                            ).apply {
                                addTarget(surface)
                                analysisReader?.surface?.let { addTarget(it) }
                                applyFlash(this)
                                applyCrop(this)
                                focusMode?.let { set(CaptureRequest.CONTROL_AF_MODE, it) }
                            }
                            configured.setRepeatingRequest(request.build(), null, handler)
                            runOnUiThread { configureTransform(preview.width, preview.height) }
                        } catch (e: Exception) {
                            // The preview stays black; taking a picture still works.
                        }
                    }

                    override fun onConfigureFailed(configured: CameraCaptureSession) {
                        // Three streams are not accepted by every camera. Drop
                        // the analysis stream and keep the viewfinder working.
                        if (analysisReader != null) {
                            analysisReader?.close()
                            analysisReader = null
                            startSession(camera, surface)
                        } else {
                            runOnUiThread { toast(getString(R.string.scan_camera_failed)) }
                        }
                    }
                },
                handler,
            )
        } catch (e: Exception) {
            toast(getString(R.string.scan_camera_failed))
        }
    }

    /**
     * Show the whole sensor. Some HALs start with a cropped region, which
     * looks exactly like a longer lens; setting the active array back to its
     * full size removes that.
     */
    private fun applyCrop(request: CaptureRequest.Builder) {
        cropRegion?.let { request.set(CaptureRequest.SCALER_CROP_REGION, it) }
    }

    private fun applyFlash(request: CaptureRequest.Builder) {        request.set(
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
                applyCrop(this)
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

    /** A low-resolution YUV frame, every ~120 ms: enough for the live outline. */
    private fun onAnalysis(reader: ImageReader) {
        val image = try {
            reader.acquireLatestImage()
        } catch (e: Exception) {
            null
        } ?: return
        try {
            val now = SystemClock.elapsedRealtime()
            if (analysisBusy || now - lastAnalysisAt < 120) return
            lastAnalysisAt = now
            analysisBusy = true
            analysisFrames++
            if (analysisFrames % 20 == 1) {
                android.util.Log.i("Scan", "analysis frame $analysisFrames")
            }
            val w = image.width
            val h = image.height
            if (w <= 0 || h <= 0) {
                analysisBusy = false
                return
            }
            val plane = image.planes[0]
            val buffer = plane.buffer
            val rowStride = plane.rowStride
            val pixelStride = plane.pixelStride
            val gray = ByteArray(w * h)
            val row = ByteArray(rowStride)
            var at = 0
            for (y in 0 until h) {
                buffer.position(y * rowStride)
                val n = minOf(buffer.remaining(), rowStride)
                if (n <= 0) break
                buffer.get(row, 0, n)
                var x = 0
                while (x < w) {
                    gray[at++] = row[x * pixelStride]
                    x++
                }
            }
            val thread = analysisThread
            if (thread == null || thread.isShutdown) {
                analysisBusy = false
                return
            }
            thread.execute {
                val corners = try {
                    Core.nativeDetectCorners(w, h, gray)
                } catch (e: Throwable) {
                    FloatArray(0)
                }
                analysisBusy = false
                runOnUiThread { applyDetection(corners) }
            }
        } catch (e: Exception) {
            analysisBusy = false
        } finally {
            image.close()
        }
    }

    /**
     * One smooth quad: reject a jump, ease the corners towards the new place,
     * and call it steady after three frames that barely moved.
     */
    private fun applyDetection(found: FloatArray) {
        if (isFinishing || isDestroyed) return
        val now = SystemClock.elapsedRealtime()
        if (found.size != 8) {
            if (now - lastFoundAt > 700) {
                smoothQuad = null
                stableFrames = 0
                overlay.setQuad(null, false)
            }
            return
        }
        lastFoundAt = now
        foundFrames++
        if (foundFrames % 20 == 1) {
            android.util.Log.i("Scan", "quad " + found.joinToString(","))
        }
        val prev = smoothQuad
        if (prev == null) {
            smoothQuad = found.copyOf()
            stableFrames = 0
        } else {
            var moved = 0f
            for (i in 0 until 8) moved = max(moved, abs(found[i] - prev[i]))
            if (moved > 0.12f) {
                found.copyInto(prev)
                stableFrames = 0
            } else {
                val a = 0.35f
                for (i in 0 until 8) prev[i] = prev[i] * (1 - a) + found[i] * a
                stableFrames = if (moved < 0.012f) stableFrames + 1 else 0
            }
        }
        overlay.setQuad(smoothQuad, stableFrames >= 3)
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
            // netTurn() counts counter-clockwise (that is how the viewfinder is
            // turned), while a bitmap rotation is clockwise. Passing it as is
            // turned every page the wrong way.
            val page = normalizeFile(raw, (360 - captureTurn) % 360)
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
        val parent = previewBox.parent as? View ?: return
        val pw = if (parent.width > 0) parent.width else viewWidth
        val ph = if (parent.height > 0) parent.height else viewHeight
        if (pw <= 0 || ph <= 0) return

        // 1. The visible window takes the shape of the screen: 3:4 in
        // portrait, 4:3 in landscape.
        val portrait = ph >= pw
        val boxAspect = if (portrait) 3f / 4f else 4f / 3f
        var bw = pw
        var bh = (bw / boxAspect).toInt()
        if (bh > ph) {
            bh = ph
            bw = (bh * boxAspect).toInt()
        }
        val boxLp = previewBox.layoutParams as? FrameLayout.LayoutParams
        if (boxLp != null && (boxLp.width != bw || boxLp.height != bh)) {
            boxLp.width = bw
            boxLp.height = bh
            boxLp.gravity = Gravity.CENTER
            previewBox.layoutParams = boxLp
            previewBox.post { configureTransform(bw, bh) }
            return
        }

        // 2. The texture has the shape of the camera stream itself, so the
        // default TextureView scaling is uniform. The turned picture is then
        // fitted *inside* the window: the whole frame stays visible, and any
        // extra space is black bars instead of a crop. No matrix is involved,
        // so the picture cannot be stretched.
        val turn = netTurn()
        val quarter = turn == 90 || turn == 270
        val camAspect = size.width.toFloat() / size.height.toFloat()
        val shownAspect = if (quarter) 1f / camAspect else camAspect
        val shownW: Int
        val shownH: Int
        if (bw.toFloat() / bh >= shownAspect) {
            shownH = bh
            shownW = (bh * shownAspect).toInt()
        } else {
            shownW = bw
            shownH = (bw / shownAspect).toInt()
        }
        val tw = if (quarter) shownH else shownW
        val th = if (quarter) shownW else shownH
        android.util.Log.i(
            "Scan",
            "preview window ${bw}x$bh turn=$turn shown=${shownW}x$shownH texture=${tw}x$th",
        )
        val tvLp = preview.layoutParams as? FrameLayout.LayoutParams
        if (tvLp != null && (tvLp.width != tw || tvLp.height != th)) {
            tvLp.width = tw
            tvLp.height = th
            tvLp.gravity = Gravity.CENTER
            preview.layoutParams = tvLp
            preview.post { configureTransform(bw, bh) }
            return
        }
        val olp = overlay.layoutParams as? FrameLayout.LayoutParams
        if (olp != null && (olp.width != tw || olp.height != th)) {
            olp.width = tw
            olp.height = th
            olp.gravity = Gravity.CENTER
            overlay.layoutParams = olp
        }
        preview.setTransform(Matrix())
        val spin = when (turn) {
            90 -> -90f
            270 -> 90f
            180 -> 180f
            else -> 0f
        }
        preview.rotation = spin
        overlay.rotation = spin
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
        analysisReader?.close()
        analysisReader = null
        taking = false
    }

    /** A rear lens with enough data to tell it apart from its neighbours. */
    private class Lens(
        val id: String,
        val focal: Float,
        val fov: Float,
        val pixels: Int,
    )

    /**
     * Every rear lens, widest sensor first. Phones expose tele, main and
     * ultra-wide as bare numbers, so the field of view does the naming: a
     * 50-90° lens is the main one, above 95° is ultra-wide, below 46° is tele.
     */
    private fun backLenses(): List<Lens> {
        val cameraManager = manager ?: return emptyList()
        // A logical camera can hide several lenses: the physical ids are not in
        // cameraIdList, but many phones still let the app open them by id.
        val ids = LinkedHashSet<String>()
        for (id in cameraManager.cameraIdList) {
            val traits = safeTraits(id) ?: continue
            if (traits.get(CameraCharacteristics.LENS_FACING) !=
                CameraCharacteristics.LENS_FACING_BACK
            ) {
                continue
            }
            ids += id
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                try {
                    ids += traits.physicalCameraIds
                } catch (e: Exception) {
                    // older Android says nothing about physical lenses
                }
            }
        }
        val out = ArrayList<Lens>()
        for (id in ids) {
            val traits = safeTraits(id) ?: continue
            if (traits.get(CameraCharacteristics.LENS_FACING) !=
                CameraCharacteristics.LENS_FACING_BACK
            ) {
                continue
            }
            val focal = traits.get(CameraCharacteristics.LENS_INFO_AVAILABLE_FOCAL_LENGTHS)
                ?.minOrNull() ?: 0f
            val phys = traits.get(CameraCharacteristics.SENSOR_INFO_PHYSICAL_SIZE)
            val wide = phys?.width ?: 0f
            val tall = phys?.height ?: 0f
            val fov = if (focal > 0f && wide > 0f && tall > 0f) {
                Math.toDegrees(2.0 * atan((wide / 2f / focal).toDouble())).toFloat()
            } else {
                0f
            }
            val pixels = traits.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
                ?.getOutputSizes(ImageFormat.JPEG)
                ?.maxOfOrNull { it.width * it.height } ?: 0
            out += Lens(id, focal, if (fov > 0f) fov else 0f, pixels)
        }
        return out.sortedByDescending { it.pixels }
    }

    private fun safeTraits(id: String): CameraCharacteristics? = try {
        manager?.getCameraCharacteristics(id)
    } catch (e: Exception) {
        null
    }

    /** Switch between the rear lenses and show which one is open. */
    private fun cycleCamera() {
        if (backIds.size <= 1) {
            toast("Система отдаёт только один задний объектив")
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
        val camera = device ?: return
        val session = session ?: return
        try {
            val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                addTarget(Surface(preview.surfaceTexture))
                applyFlash(this)
                applyCrop(this)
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
        // still capture and the least distortion.
        val fourThree = sizes.filter {
            it.width <= 1920 && it.height <= 1920 &&
                abs(it.width.toFloat() / it.height - 4f / 3f) < 0.06f
        }
        if (fourThree.isNotEmpty()) return fourThree.maxByOrNull { it.width * it.height }
        return sizes.filter { it.width <= 1920 && it.height <= 1920 }
            .minByOrNull { abs(it.width.toFloat() / it.height - 4f / 3f) }
            ?: sizes.minByOrNull { it.width * it.height }
    }

    /** A small YUV stream for the live outline: same 4:3 shape, 640×480-ish. */
    private fun chooseAnalysis(sizes: Array<Size>, preview: Size): Size? {
        if (sizes.isEmpty()) return null
        val target = preview.width.toFloat() / preview.height
        return sizes
            .filter { it.width <= 800 && it.height <= 800 }
            .filter { abs(it.width.toFloat() / it.height - target) < 0.02f }
            .maxByOrNull { it.width * it.height }
            ?: sizes.filter { it.width <= 640 && it.height <= 480 }
                .maxByOrNull { it.width * it.height }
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
