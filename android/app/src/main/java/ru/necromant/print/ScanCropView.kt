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
            resetQuad()
            invalidate()
        }

    /** 0 colour, 1 grey, 2 black and white. */
    var filter = 0
        set(value) {
            field = value
            paint.colorFilter = filterOf(value)
            invalidate()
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

    private fun filterOf(mode: Int): ColorMatrixColorFilter? = when (mode) {
        1 -> ColorMatrixColorFilter(
            ColorMatrix(
                floatArrayOf(
                    0.404f, 0.792f, 0.154f, 0f, -30f,
                    0.404f, 0.792f, 0.154f, 0f, -30f,
                    0.404f, 0.792f, 0.154f, 0f, -30f,
                    0f, 0f, 0f, 1f, 0f,
                ),
            ),
        )
        2 -> ColorMatrixColorFilter(
            ColorMatrix(
                floatArrayOf(
                    0.66f, 1.29f, 0.25f, 0f, -160f,
                    0.66f, 1.29f, 0.25f, 0f, -160f,
                    0.66f, 1.29f, 0.25f, 0f, -160f,
                    0f, 0f, 0f, 1f, 0f,
                ),
            ),
        )
        else -> null
    }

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
        val b = bitmap ?: return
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

        if (showLoupe) drawLoupe(canvas, b)
    }

    /** The magnifier sits in the view corner farthest from the finger. */
    private fun drawLoupe(canvas: Canvas, b: Bitmap) {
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
        val outW = ((top + bottom) / 2f).roundToInt().coerceIn(200, 2200)
        val outH = ((left + right) / 2f).roundToInt().coerceIn(200, 3000)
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
        if (filter != 0) clean(out, filter == 2)
        return out
    }

    /**
     * The paper is made white and the ink dark, whatever the lighting was:
     * the local background is estimated and divided out, then the levels are
     * stretched. «Текст» also cuts the result into pure black and white.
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
        // Integral image: one subtraction gives the mean of any local window,
        // which is the paper brightness under that part of the page.
        val stride = w + 1
        val integral = IntArray(stride * (h + 1))
        for (y in 0 until h) {
            var row = 0
            for (x in 0 until w) {
                row += gray[y * w + x]
                integral[(y + 1) * stride + x + 1] = integral[y * stride + x + 1] + row
            }
        }
        val radius = (min(w, h) / 32).coerceAtLeast(8)
        for (y in 0 until h) {
            val y0 = (y - radius).coerceAtLeast(0)
            val y1 = (y + radius).coerceAtMost(h - 1)
            for (x in 0 until w) {
                val x0 = (x - radius).coerceAtLeast(0)
                val x1 = (x + radius).coerceAtMost(w - 1)
                val sum = integral[(y1 + 1) * stride + x1 + 1] -
                    integral[y0 * stride + x1 + 1] -
                    integral[(y1 + 1) * stride + x0] +
                    integral[y0 * stride + x0]
                val area = (x1 - x0 + 1) * (y1 - y0 + 1)
                val background = (sum / area).coerceAtLeast(1)
                val lifted = (gray[y * w + x] * 220 / background).coerceIn(0, 255)
                var v = when {
                    lifted >= 215 -> 255
                    lifted <= 60 -> 0
                    else -> (lifted - 60) * 255 / (215 - 60)
                }
                if (hard) v = if (v > 150) 255 else 0
                pixels[y * w + x] = Color.rgb(v, v, v)
            }
        }
        bitmap.setPixels(pixels, 0, w, 0, 0, w, h)
    }
}
