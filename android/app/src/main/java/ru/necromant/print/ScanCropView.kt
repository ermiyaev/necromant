package ru.necromant.print

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorMatrix
import android.graphics.ColorMatrixColorFilter
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.os.Build
import android.util.AttributeSet
import android.view.MotionEvent
import android.view.View
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * The crop frame over a photographed page. Four corner handles, four side
 * handles and the frame itself can be moved. A magnifier follows the drag and
 * keeps to the corner farthest from the finger, so it never hides the corner
 * being placed.
 */
class ScanCropView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
) : View(context, attrs) {

    var bitmap: Bitmap? = null
        set(value) {
            field = value
            setPreview(null)
            resetQuad()
            invalidate()
        }

    /** 0 colour, 1 grey, 2 black and white, 3 light, 4 shadows, 5 ink. */
    var filter = 0
        set(value) {
            field = value
            invalidate()
        }

    /** A small copy with the chosen filter already applied, shown while cropping. */
    private var preview: Bitmap? = null

    fun setPreview(bitmap: Bitmap?) {
        val old = preview
        preview = bitmap
        if (old != null && old !== bitmap) old.recycle()
        invalidate()
    }

    /** Copies the page (or the given bitmap), runs the filter: the true result. */
    fun filteredCopy(source: Bitmap? = bitmap): Bitmap? {
        if (source == null) return null
        val copy = try {
            source.copy(Bitmap.Config.ARGB_8888, true)
        } catch (e: Exception) {
            return null
        }
        when (filter) {
            0 -> enhance(copy)
            1 -> clean(copy, false)
            2 -> clean(copy, true)
            3 -> lightClean(copy)
            4 -> shadowsOut(copy)
            5 -> inkOut(copy)
        }
        return copy
    }

    private val paint = Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG)
    private val framePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 2.5f * resources.displayMetrics.density
        color = Color.parseColor("#57D08D")
    }
    private val dim = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.parseColor("#99000000") }
    private val handle = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.parseColor("#57D08D") }
    private val handleRing = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 2f * resources.displayMetrics.density
        color = Color.WHITE
    }
    private val loupeRing = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 2.5f * resources.displayMetrics.density
        color = Color.parseColor("#57D08D")
    }
    private val loupeFill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE }
    private val cross = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        strokeWidth = 1f * resources.displayMetrics.density
        color = Color.parseColor("#8057D08D")
    }

    /** Corners in bitmap fractions: x0,y0, x1,y1, x2,y2, x3,y3 clockwise. */
    private val quad = FloatArray(8)

    private var active = -1
    private var downX = 0f
    private var downY = 0f
    private var curX = 0f
    private var curY = 0f
    private val start = FloatArray(8)
    private var loupeX = 0f
    private var loupeY = 0f
    private var showLoupe = false

    /** Called when the frame changes, e.g. to enable the next button. */
    var onChanged: (() -> Unit)? = null

    /** True once the person has moved the frame; auto-detection then leaves it. */
    var userTouched = false
        private set

    private val density = resources.displayMetrics.density
    private val cornerRadius = 30f * density
    private val sideRadius = 18f * density
    private val loupeRadius = 56f * density

    /** The picture never reaches the screen edge: the system back gesture lives there. */
    private val edgeInset = 30f * density

    init {
        paint.colorFilter = filterOf(0)
        resetQuad()
    }

    /** The preview is filtered for real; a colour matrix would lie. */
    private fun filterOf(mode: Int): ColorMatrixColorFilter? = null

    /** Start a little inside the photo, not on its very edge. */
    fun resetQuad() {
        val inset = 0.07f
        val p = floatArrayOf(
            inset, inset,
            1f - inset, inset,
            1f - inset, 1f - inset,
            inset, 1f - inset,
        )
        p.copyInto(quad)
        active = -1
        showLoupe = false
        userTouched = false
        invalidate()
    }

    /**
     * Turn the page a quarter clockwise. The frame is turned with it, so the
     * already placed corners keep hugging the same edges of the sheet.
     */
    fun turnQuarter() {
        setPreview(null)
        val b = bitmap ?: return
        val turned = try {
            Bitmap.createBitmap(b, 0, 0, b.width, b.height, Matrix().apply { postRotate(90f) }, true)
        } catch (e: Exception) {
            return
        }
        val moved = FloatArray(8)
        for (i in 0 until 4) {
            val x = quad[i * 2]
            val y = quad[i * 2 + 1]
            moved[((i + 1) % 4) * 2] = 1f - y
            moved[((i + 1) % 4) * 2 + 1] = x
        }
        bitmap = turned
        moved.copyInto(quad)
        userTouched = true
        invalidate()
        onChanged?.invoke()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        // A handle dragged at the very edge competes with the back gesture.
        // Asking the system to ignore our edge strips makes the drag win.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && w > 0 && h > 0) {
            val strip = (24f * density).toInt()
            val tall = min(h, (200f * density).toInt())
            systemGestureExclusionRects = listOf(
                Rect(0, 0, strip, tall),
                Rect(w - strip, 0, w, tall),
            )
        }
    }

    /** Corners from the detector, in bitmap fractions, clockwise from top-left. */
    fun setQuad(corners: FloatArray) {
        if (corners.size != 8) return
        corners.copyInto(quad)
        active = -1
        showLoupe = false
        userTouched = false
        invalidate()
    }

    fun imageRect(): RectF {
        val b = bitmap ?: return RectF()
        if (b.width == 0 || b.height == 0 || width == 0 || height == 0) return RectF()
        val availW = (width - edgeInset * 2f).coerceAtLeast(1f)
        val availH = (height - edgeInset * 2f).coerceAtLeast(1f)
        val k = min(availW / b.width.toFloat(), availH / b.height.toFloat())
        val w = b.width * k
        val h = b.height * k
        val left = (width - w) / 2f
        val top = (height - h) / 2f
        return RectF(left, top, left + w, top + h)
    }

    private fun screenX(i: Int): Float = imageRect().left + quad[i * 2] * imageRect().width()

    private fun screenY(i: Int): Float = imageRect().top + quad[i * 2 + 1] * imageRect().height()

    private fun midpoint(i: Int): FloatArray {
        val j = (i + 1) % 4
        return floatArrayOf((screenX(i) + screenX(j)) / 2f, (screenY(i) + screenY(j)) / 2f)
    }

    override fun onDraw(canvas: Canvas) {
        val b = preview ?: bitmap ?: return
        val r = imageRect()
        if (r.width() <= 0f) return
        canvas.drawColor(Color.BLACK)
        canvas.drawBitmap(b, null, r, paint)

        // Dim everything outside the frame.
        val path = Path().apply {
            fillType = Path.FillType.EVEN_ODD
            addRect(0f, 0f, width.toFloat(), height.toFloat(), Path.Direction.CW)
            moveTo(screenX(0), screenY(0))
            lineTo(screenX(1), screenY(1))
            lineTo(screenX(2), screenY(2))
            lineTo(screenX(3), screenY(3))
            close()
        }
        canvas.drawPath(path, dim)

        // Sides and a light inner grid.
        canvas.drawPath(
            Path().apply {
                moveTo(screenX(0), screenY(0))
                lineTo(screenX(1), screenY(1))
                lineTo(screenX(2), screenY(2))
                lineTo(screenX(3), screenY(3))
                close()
            },
            framePaint,
        )

        // Side handles: small rings at the middle of each side.
        for (i in 0 until 4) {
            val m = midpoint(i)
            canvas.drawCircle(m[0], m[1], sideRadius * 0.42f, handle)
            canvas.drawCircle(m[0], m[1], sideRadius * 0.42f, handleRing)
        }

        // Corner handles.
        for (i in 0 until 4) {
            val x = screenX(i)
            val y = screenY(i)
            canvas.drawCircle(x, y, cornerRadius * 0.38f, handle)
            canvas.drawCircle(x, y, cornerRadius * 0.38f, handleRing)
            if (active == i) {
                canvas.drawCircle(x, y, cornerRadius * 0.62f, framePaint)
            }
        }

        if (showLoupe) {
            // The magnifier follows the corner itself, not the finger: the
            // finger may be 20-30 dp away from the handle, and aiming at the
            // cross under it then put the corner somewhere else.
            val fx = if (active in 0..3) screenX(active) else curX
            val fy = if (active in 0..3) screenY(active) else curY
            drawLoupe(canvas, b, fx, fy)
        }
    }

    /** The magnifier sits in the view corner farthest from the finger. */
    private fun drawLoupe(canvas: Canvas, b: Bitmap, curX: Float, curY: Float) {
        val margin = loupeRadius + 18f * density
        val spots = arrayOf(
            floatArrayOf(margin, margin),
            floatArrayOf(width - margin, margin),
            floatArrayOf(width - margin, height - margin),
            floatArrayOf(margin, height - margin),
        )
        var best = spots[0]
        var bestDistance = -1f
        for (spot in spots) {
            val d = hypot(spot[0] - curX, spot[1] - curY)
            if (d > bestDistance) {
                bestDistance = d
                best = spot
            }
        }
        loupeX = best[0]
        loupeY = best[1]
        val clip = Path().apply { addCircle(loupeX, loupeY, loupeRadius, Path.Direction.CW) }
        canvas.save()
        canvas.clipPath(clip)
        canvas.drawCircle(loupeX, loupeY, loupeRadius, loupeFill)
        val zoom = 2.6f
        canvas.translate(loupeX, loupeY)
        canvas.scale(zoom, zoom)
        canvas.translate(-curX, -curY)
        canvas.drawBitmap(b, null, imageRect(), paint)
        canvas.restore()
        canvas.drawCircle(loupeX, loupeY, loupeRadius, loupeRing)
        canvas.drawLine(loupeX - 12f * density, loupeY, loupeX + 12f * density, loupeY, cross)
        canvas.drawLine(loupeX, loupeY - 12f * density, loupeX, loupeY + 12f * density, cross)
    }

    /** The nearest handle wins: a corner is always preferred over a side. */
    private fun hit(x: Float, y: Float): Int {
        var best = -1
        var nearest = cornerRadius
        for (i in 0 until 4) {
            val d = hypot(x - screenX(i), y - screenY(i))
            if (d <= nearest) {
                nearest = d
                best = i
            }
        }
        if (best >= 0) return best
        nearest = sideRadius
        for (i in 0 until 4) {
            val m = midpoint(i)
            val d = hypot(x - m[0], y - m[1])
            if (d <= nearest) {
                nearest = d
                best = 4 + i
            }
        }
        if (best >= 0) return best
        if (inside(x, y)) return 8
        return -1
    }

    private fun inside(x: Float, y: Float): Boolean {
        var hit = false
        var j = 3
        for (i in 0 until 4) {
            val xi = screenX(i)
            val yi = screenY(i)
            val xj = screenX(j)
            val yj = screenY(j)
            if ((yi > y) != (yj > y) &&
                x < (xj - xi) * (y - yi) / (yj - yi + 1e-6f) + xi
            ) {
                hit = !hit
            }
            j = i
        }
        return hit
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (bitmap == null) return false
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                active = hit(event.x, event.y)
                if (active < 0) return false
                userTouched = true
                // A corner jumps under the finger: from then on it moves 1:1,
                // so the cross in the magnifier is exactly the new corner.
                if (active < 4) {
                    val r = imageRect()
                    if (r.width() > 0f && r.height() > 0f) {
                        quad[active * 2] =
                            ((event.x - r.left) / r.width()).coerceIn(0f, 1f)
                        quad[active * 2 + 1] =
                            ((event.y - r.top) / r.height()).coerceIn(0f, 1f)
                    }
                }
                downX = event.x
                downY = event.y
                curX = event.x
                curY = event.y
                quad.copyInto(start)
                showLoupe = active in 0..7
                invalidate()
            }

            MotionEvent.ACTION_MOVE -> {
                if (active < 0) return false
                curX = event.x
                curY = event.y
                applyDrag()
                invalidate()
            }

            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                active = -1
                showLoupe = false
                invalidate()
            }
        }
        return true
    }

    private fun applyDrag() {
        val r = imageRect()
        if (r.width() <= 0f || r.height() <= 0f) return
        val dxNorm = (curX - downX) / r.width()
        val dyNorm = (curY - downY) / r.height()
        when {
            active < 4 -> {
                quad[active * 2] = start[active * 2] + dxNorm
                quad[active * 2 + 1] = start[active * 2 + 1] + dyNorm
            }
            active < 8 -> {
                val i = active - 4
                val j = (i + 1) % 4
                val ax = r.left + start[i * 2] * r.width()
                val ay = r.top + start[i * 2 + 1] * r.height()
                val bx = r.left + start[j * 2] * r.width()
                val by = r.top + start[j * 2 + 1] * r.height()
                val ex = bx - ax
                val ey = by - ay
                val len = hypot(ex, ey)
                if (len < 1f) return
                val nx = -ey / len
                val ny = ex / len
                val move = (curX - downX) * nx + (curY - downY) * ny
                val ox = move * nx / r.width()
                val oy = move * ny / r.height()
                quad[i * 2] = start[i * 2] + ox
                quad[i * 2 + 1] = start[i * 2 + 1] + oy
                quad[j * 2] = start[j * 2] + ox
                quad[j * 2 + 1] = start[j * 2 + 1] + oy
            }
            else -> {
                for (k in 0 until 4) {
                    quad[k * 2] = start[k * 2] + dxNorm
                    quad[k * 2 + 1] = start[k * 2 + 1] + dyNorm
                }
            }
        }
        for (k in quad.indices) quad[k] = quad[k].coerceIn(0.002f, 0.998f)
        onChanged?.invoke()
    }

    /** The page as a straightened picture, filtered and ready to print. */
    fun crop(): Bitmap? {
        val b = bitmap ?: return null
        val w = b.width.toFloat()
        val h = b.height.toFloat()
        val src = floatArrayOf(
            quad[0] * w, quad[1] * h,
            quad[2] * w, quad[3] * h,
            quad[4] * w, quad[5] * h,
            quad[6] * w, quad[7] * h,
        )
        val top = hypot(src[2] - src[0], src[3] - src[1])
        val bottom = hypot(src[6] - src[4], src[7] - src[5])
        val left = hypot(src[6] - src[0], src[7] - src[1])
        val right = hypot(src[4] - src[2], src[5] - src[3])
        var outW = ((top + bottom) / 2f).roundToInt().coerceAtLeast(200)
        var outH = ((left + right) / 2f).roundToInt().coerceAtLeast(200)
        // One factor for both sides. Clamping them separately squashed a wide
        // page: 3200 px became 2200 while the height stayed as it was.
        // A page below the print sheet (2480) had to be enlarged on the way to
        // the printer, which is exactly what made scanned text soft.
        // The page is never smaller than the print sheet (2480 px), so it is not
        // enlarged on the way to paper; the source photo is what carries detail.
        val limit = 2480f / max(outW, outH).toFloat()
        if (limit < 1f) {
            outW = (outW * limit).roundToInt().coerceAtLeast(200)
            outH = (outH * limit).roundToInt().coerceAtLeast(200)
        }
        val dst = floatArrayOf(
            0f, 0f,
            outW.toFloat(), 0f,
            outW.toFloat(), outH.toFloat(),
            0f, outH.toFloat(),
        )
        val matrix = Matrix()
        if (!matrix.setPolyToPoly(src, 0, dst, 0, 4)) {
            // A degenerate frame: fall back to the plain rectangle.
            matrix.setRectToRect(RectF(0f, 0f, w, h), RectF(0f, 0f, outW.toFloat(), outH.toFloat()), Matrix.ScaleToFit.FILL)
        }
        val out = Bitmap.createBitmap(outW, outH, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(out)
        canvas.drawColor(Color.WHITE)
        canvas.drawBitmap(b, matrix, Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG))
        // «Улучшить» sharpens and lifts the colour; the others share clean().
        when (filter) {
            0 -> enhance(out)
            1 -> clean(out, false)
            2 -> clean(out, true)
            3 -> lightClean(out)
            4 -> shadowsOut(out)
            5 -> inkOut(out)
        }
        return out
    }

    /**
     * «Улучшить», the filter CamScanner opens with: a little sharpening, a
     * little more contrast and colour. Expensive by design: one box blur for
     * the unsharp mask, then one pass over every pixel.
     */
    private fun enhance(bitmap: Bitmap) {
        val w = bitmap.width
        val h = bitmap.height
        if (w < 3 || h < 3) return
        val src = IntArray(w * h)
        bitmap.getPixels(src, 0, w, 0, 0, w, h)
        // 3x3 box blur of the luminance, used only as the unsharp reference.
        val blur = IntArray(w * h)
        for (y in 0 until h) {
            val y0 = (y - 1).coerceAtLeast(0)
            val y1 = (y + 1).coerceAtMost(h - 1)
            for (x in 0 until w) {
                val x0 = (x - 1).coerceAtLeast(0)
                val x1 = (x + 1).coerceAtMost(w - 1)
                var sum = 0
                for (yy in y0..y1) {
                    for (xx in x0..x1) {
                        val c = src[yy * w + xx]
                        sum += (299 * ((c shr 16) and 0xff) +
                            587 * ((c shr 8) and 0xff) +
                            114 * (c and 0xff)) / 1000
                    }
                }
                blur[y * w + x] = sum / ((x1 - x0 + 1) * (y1 - y0 + 1))
            }
        }
        for (y in 0 until h) {
            for (x in 0 until w) {
                val c = src[y * w + x]
                val r = (c shr 16) and 0xff
                val g = (c shr 8) and 0xff
                val b = c and 0xff
                val lum = (299 * r + 587 * g + 114 * b) / 1000
                // Unsharp: push every pixel away from its neighbourhood.
                val edge = (lum - blur[y * w + x]).coerceIn(-40, 40) * 0.9f
                var nr = r + edge
                var ng = g + edge
                var nb = b + edge
                // Contrast around mid grey, then a mild colour lift.
                nr = ((nr - 128) * 1.12f + 128)
                ng = ((ng - 128) * 1.12f + 128)
                nb = ((nb - 128) * 1.12f + 128)
                val mean = (nr + ng + nb) / 3f
                nr = mean + (nr - mean) * 1.18f
                ng = mean + (ng - mean) * 1.18f
                nb = mean + (nb - mean) * 1.18f
                src[y * w + x] = Color.rgb(
                    nr.toInt().coerceIn(0, 255),
                    ng.toInt().coerceIn(0, 255),
                    nb.toInt().coerceIn(0, 255),
                )
            }
        }
        bitmap.setPixels(src, 0, w, 0, 0, w, h)
    }

    /**
     * The expensive pass: three-by-three median to drop sensor noise, then the
     * same background division done per colour channel, so a page shot under a
     * lamp comes out even without losing the colour of a stamp or a pen. A
     * light saturation lift finishes it. This is the «магический свет» idea:
     * shadows go, colour stays.
     */
    /**
     * «Без теней», gentler than «свет»: the lamp gradient is flattened but the
     * page keeps its natural tone instead of being pushed to pure white.
     */
    private fun shadowsOut(bitmap: Bitmap) {
        val w = bitmap.width
        val h = bitmap.height
        if (w < 3 || h < 3) return
        val pixels = IntArray(w * h)
        bitmap.getPixels(pixels, 0, w, 0, 0, w, h)
        val stride = w + 1
        val sum = LongArray(stride * (h + 1))
        for (y in 0 until h) {
            var row = 0L
            for (x in 0 until w) {
                val c = pixels[y * w + x]
                val lum = (299 * ((c shr 16) and 0xff) +
                    587 * ((c shr 8) and 0xff) +
                    114 * (c and 0xff)) / 1000
                row += lum.toLong()
                sum[(y + 1) * stride + x + 1] = sum[y * stride + x + 1] + row
            }
        }
        val radius = (min(w, h) / 10).coerceAtLeast(16)
        for (y in 0 until h) {
            val y0 = (y - radius).coerceAtLeast(0)
            val y1 = (y + radius).coerceAtMost(h - 1)
            for (x in 0 until w) {
                val x0 = (x - radius).coerceAtLeast(0)
                val x1 = (x + radius).coerceAtMost(w - 1)
                val area = (x1 - x0 + 1).toLong() * (y1 - y0 + 1)
                val s = sum[(y1 + 1) * stride + x1 + 1] -
                    sum[y0 * stride + x1 + 1] -
                    sum[(y1 + 1) * stride + x0] +
                    sum[y0 * stride + x0]
                val background = (s / area).coerceAtLeast(8)
                // Half way to white: shadow gone, the page still a photograph.
                val gain = (1f + (215f / background - 1f) * 0.65f).coerceIn(0.8f, 2f)
                val c = pixels[y * w + x]
                pixels[y * w + x] = Color.rgb(
                    ((((c shr 16) and 0xff) * gain).toInt()).coerceIn(0, 255),
                    ((((c shr 8) and 0xff) * gain).toInt()).coerceIn(0, 255),
                    (((c and 0xff) * gain).toInt()).coerceIn(0, 255),
                )
            }
        }
        bitmap.setPixels(pixels, 0, w, 0, 0, w, h)
    }

    /**
     * «Без почерка»: a blue or green pen is dropped, the printed text stays.
     * Handwriting is the only strongly coloured thing on a page, so a pixel
     * whose colour is far from grey becomes paper.
     */
    private fun inkOut(bitmap: Bitmap) {
        val w = bitmap.width
        val h = bitmap.height
        if (w < 3 || h < 3) return
        val pixels = IntArray(w * h)
        bitmap.getPixels(pixels, 0, w, 0, 0, w, h)

        // A pen leaves colour, a printer leaves grey. Two tests, not one: a
        // strong colour anywhere, and a faint colour only in the dark places
        // where a JPEG of a pen stroke fades out.
        val ink = ByteArray(w * h)
        val lum = ByteArray(w * h)
        for (i in pixels.indices) {
            val c = pixels[i]
            val r = (c shr 16) and 0xff
            val g = (c shr 8) and 0xff
            val b = c and 0xff
            val l = (299 * r + 587 * g + 114 * b) / 1000
            lum[i] = l.toByte()
            val chroma = max(abs(r - g), max(abs(g - b), abs(r - b)))
            if ((chroma > 16 && l < 235) || (chroma > 9 && l < 200)) {
                ink[i] = 1
            }
        }

        // A lone coloured pixel is camera noise, not a stroke: keep only the
        // pixels that have neighbours. That is what removes the speckles.
        val mask = ByteArray(w * h)
        for (y in 1 until h - 1) {
            for (x in 1 until w - 1) {
                val i = y * w + x
                if (ink[i].toInt() == 0) continue
                var around = 0
                if (ink[i - 1].toInt() != 0) around++
                if (ink[i + 1].toInt() != 0) around++
                if (ink[i - w].toInt() != 0) around++
                if (ink[i + w].toInt() != 0) around++
                if (ink[i - w - 1].toInt() != 0) around++
                if (ink[i - w + 1].toInt() != 0) around++
                if (ink[i + w - 1].toInt() != 0) around++
                if (ink[i + w + 1].toInt() != 0) around++
                if (around >= 2) mask[i] = 1
            }
        }

        // The anti-aliased edge of a stroke keeps a pale colour of its own and
        // stayed as a ghost: grow the mask by one pixel to take it as well.
        val grown = ByteArray(w * h)
        for (y in 1 until h - 1) {
            for (x in 1 until w - 1) {
                val i = y * w + x
                if (mask[i].toInt() == 0) continue
                grown[i] = 1
                grown[i - 1] = 1
                grown[i + 1] = 1
                grown[i - w] = 1
                grown[i + w] = 1
                grown[i - w - 1] = 1
                grown[i - w + 1] = 1
                grown[i + w - 1] = 1
                grown[i + w + 1] = 1
            }
        }

        // Paper brightness over a coarse grid of the pixels that stay: a flat
        // grey painted the erased area as bright blocks, which was the main
        // artefact. The cells follow the page.
        val cell = 24
        val gw = (w + cell - 1) / cell
        val gh = (h + cell - 1) / cell
        val sum = LongArray(gw * gh)
        val count = IntArray(gw * gh)
        for (y in 0 until h) {
            val gy = y / cell
            for (x in 0 until w) {
                val i = y * w + x
                if (grown[i].toInt() != 0) continue
                val gi = gy * gw + (x / cell)
                sum[gi] += (lum[i].toInt() and 0xff).toLong()
                count[gi]++
            }
        }
        val paper = FloatArray(gw * gh)
        for (gi in paper.indices) {
            paper[gi] = if (count[gi] > 0) sum[gi].toFloat() / count[gi] else 200f
        }
        for (y in 0 until h) {
            val gy = y / cell
            for (x in 0 until w) {
                val i = y * w + x
                if (grown[i].toInt() == 0) continue
                val v = paper[gy * gw + (x / cell)].toInt().coerceIn(0, 255)
                pixels[i] = Color.rgb(v, v, v)
            }
        }
        bitmap.setPixels(pixels, 0, w, 0, 0, w, h)
        clean(bitmap, false)
    }

    /**
     * «Свет»: the lamp and the shadow are divided out, paper goes white, ink
     * keeps its colour. The illumination map is built from a coarse grid of
     * cells (a cell's paper is brighter than its ink), blurred and enlarged,
     * so it is smooth by construction. Per-pixel estimates from a small window
     * used to leave grey blotches wherever the window caught a letter.
     */
    private fun lightClean(bitmap: Bitmap) {
        val w = bitmap.width
        val h = bitmap.height
        if (w < 8 || h < 8) return
        val pixels = IntArray(w * h)
        bitmap.getPixels(pixels, 0, w, 0, 0, w, h)

        // 1. A grid of cells; each cell learns how bright its paper is.
        val step = max(4, min(w, h) / 90)
        val gw = (w + step - 1) / step
        val gh = (h + step - 1) / step
        val cells = FloatArray(gw * gh)
        for (gy in 0 until gh) {
            for (gx in 0 until gw) {
                val x0 = gx * step
                val y0 = gy * step
                val x1 = min(w, x0 + step)
                val y1 = min(h, y0 + step)
                var sum = 0.0
                var sum2 = 0.0
                var n = 0
                for (y in y0 until y1) {
                    for (x in x0 until x1) {
                        val c = pixels[y * w + x]
                        val lum = (299 * ((c shr 16) and 0xff) +
                            587 * ((c shr 8) and 0xff) +
                            114 * (c and 0xff)) / 1000.0
                        sum += lum
                        sum2 += lum * lum
                        n++
                    }
                }
                val mean = sum / n
                val deviation = kotlin.math.sqrt((sum2 / n - mean * mean).coerceAtLeast(0.0))
                // Paper is the bright part of a cell, ink the dark one.
                cells[gy * gw + gx] = (mean + 0.9 * deviation).coerceIn(40.0, 255.0).toFloat()
            }
        }
        // 2. Blur the grid twice: the lamp changes slowly, letters not at all.
        val smooth = FloatArray(gw * gh)
        repeat(2) {
            for (gy in 0 until gh) {
                for (gx in 0 until gw) {
                    var sum = 0f
                    var n = 0
                    for (dy in -1..1) {
                        val yy = gy + dy
                        if (yy < 0 || yy >= gh) continue
                        for (dx in -1..1) {
                            val xx = gx + dx
                            if (xx < 0 || xx >= gw) continue
                            sum += cells[yy * gw + xx]
                            n++
                        }
                    }
                    smooth[gy * gw + gx] = sum / n
                }
            }
            smooth.copyInto(cells)
        }

        // 3. Every pixel is divided by the paper brightness under it.
        for (y in 0 until h) {
            val gy = (y / step).coerceAtMost(gh - 1)
            for (x in 0 until w) {
                val gx = (x / step).coerceAtMost(gw - 1)
                val background = cells[gy * gw + gx].coerceAtLeast(30f)
                val gain = (250f / background).coerceIn(0.9f, 2.6f)
                val c = pixels[y * w + x]
                var r = (((c shr 16) and 0xff) * gain).toInt()
                var g = (((c shr 8) and 0xff) * gain).toInt()
                var b = ((c and 0xff) * gain).toInt()
                var mean = (r + g + b) / 3
                var chroma = max(r, max(g, b)) - min(r, min(g, b))
                // Paper is grey. Whatever faint blue or green tint the lamp and
                // the JPEG left in a bright, almost neutral pixel is noise, and
                // dividing by the paper turned it into speckles.
                if (mean > 190 && chroma < 35) {
                    r = mean
                    g = mean
                    b = mean
                } else if (mean in 20..230 && chroma > 20) {
                    // Ink stays ink: a coloured stroke is deepened a little and
                    // lifted, otherwise the division leaves it washed out.
                    r = (mean + (r - mean) * 1.2f).toInt()
                    g = (mean + (g - mean) * 1.2f).toInt()
                    b = (mean + (b - mean) * 1.2f).toInt()
                    if (chroma > 35) {
                        r = (r * 0.94f).toInt()
                        g = (g * 0.94f).toInt()
                        b = (b * 0.94f).toInt()
                    }
                }
                // Bright paper snaps to pure white, the way a scan should look.
                if (mean > 243 && background > 150f) {
                    r = 255
                    g = 255
                    b = 255
                }
                pixels[y * w + x] = Color.rgb(
                    r.coerceIn(0, 255),
                    g.coerceIn(0, 255),
                    b.coerceIn(0, 255),
                )
            }
        }
        bitmap.setPixels(pixels, 0, w, 0, 0, w, h)
    }

    /**
     * Paper white, ink dark, shadows gone. The local background is estimated
     * and divided out (this is what removes a shadow or a lamp hotspot), then
     * the levels are stretched. «Текст» instead binarizes with Sauvola's rule,
     * which stays readable under uneven light where a global threshold would
     * eat half the page.
     */
    private fun clean(bitmap: Bitmap, hard: Boolean) {
        val w = bitmap.width
        val h = bitmap.height
        if (w < 2 || h < 2) return
        val pixels = IntArray(w * h)
        bitmap.getPixels(pixels, 0, w, 0, 0, w, h)
        val gray = IntArray(w * h)
        for (i in gray.indices) {
            val c = pixels[i]
            gray[i] = (299 * Color.red(c) + 587 * Color.green(c) + 114 * Color.blue(c)) / 1000
        }
        // A dark page is inverted up front: ink on a screen or on dark paper is
        // lighter than its background, and both filters below assume the usual
        // "dark ink on light paper".
        var total = 0L
        for (v in gray) total += v
        if (total / (w.toLong() * h) < 100) {
            for (i in gray.indices) gray[i] = 255 - gray[i]
        }
        // Integral images of the value and of its square: one subtraction each
        // gives the mean and the deviation of any window.
        val stride = w + 1
        val sum = LongArray(stride * (h + 1))
        val sq = LongArray(stride * (h + 1))
        for (y in 0 until h) {
            var rowSum = 0L
            var rowSq = 0L
            for (x in 0 until w) {
                val v = gray[y * w + x].toLong()
                rowSum += v
                rowSq += v * v
                sum[(y + 1) * stride + x + 1] = sum[y * stride + x + 1] + rowSum
                sq[(y + 1) * stride + x + 1] = sq[y * stride + x + 1] + rowSq
            }
        }
        // A window of about 1/16 of the page is large enough to see the paper
        // behind the text and small enough to follow a shadow.
        val radius = (min(w, h) / 16).coerceAtLeast(12)
        var black = 0L
        for (y in 0 until h) {
            val y0 = (y - radius).coerceAtLeast(0)
            val y1 = (y + radius).coerceAtMost(h - 1)
            for (x in 0 until w) {
                val x0 = (x - radius).coerceAtLeast(0)
                val x1 = (x + radius).coerceAtMost(w - 1)
                val area = (x1 - x0 + 1).toLong() * (y1 - y0 + 1)
                val s = sum[(y1 + 1) * stride + x1 + 1] -
                    sum[y0 * stride + x1 + 1] -
                    sum[(y1 + 1) * stride + x0] +
                    sum[y0 * stride + x0]
                val mean = (s / area).toInt().coerceAtLeast(1)
                val v = gray[y * w + x]
                val out: Int
                if (hard) {
                    val q = sq[(y1 + 1) * stride + x1 + 1] -
                        sq[y0 * stride + x1 + 1] -
                        sq[(y1 + 1) * stride + x0] +
                        sq[y0 * stride + x0]
                    val variance = (q / area - (mean.toLong() * mean)).coerceAtLeast(0)
                    val deviation = kotlin.math.sqrt(variance.toDouble()).toInt()
                    // Sauvola: threshold sinks in flat areas and rises on edges.
                    val threshold = mean * (1.0 + 0.25 * (deviation / 128.0 - 1.0))
                    out = if (v > threshold) 255 else 0
                    if (out == 0) black++
                } else {
                    val lifted = (v * 235 / mean).coerceIn(0, 255)
                    val stretched = when {
                        lifted >= 225 -> 255
                        lifted <= 45 -> 0
                        else -> (lifted - 45) * 255 / (225 - 45)
                    }
                    out = stretched
                }
                pixels[y * w + x] = Color.rgb(out, out, out)
            }
        }
        // A photographed screen or a dark surface has light text on a dark
        // background: Sauvola keeps that polarity, so the page would print as a
        // black sheet. Text is always the minority of a page, so a result that
        // is mostly black is inverted — the person gets black text on white.
        if (hard && black * 100 / (w.toLong() * h) > 55) {
            for (i in pixels.indices) {
                val c = Color.red(pixels[i])
                pixels[i] = Color.rgb(255 - c, 255 - c, 255 - c)
            }
        }
        bitmap.setPixels(pixels, 0, w, 0, 0, w, h)
    }
}
