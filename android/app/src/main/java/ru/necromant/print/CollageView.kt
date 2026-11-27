package ru.necromant.print

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.util.AttributeSet
import android.view.GestureDetector
import android.view.MotionEvent
import android.view.View
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * The collage sheet: an A4 page with photographs on it. In «Сетка» the pictures
 * fill cells of their own; in «Свободно» each one is dragged, pinched and turned
 * by hand. The same drawing code paints the screen, the gallery picture and the
 * PDF, so what is seen is what is saved.
 */
class CollageView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
) : View(context, attrs) {

    /** One photograph and where it lies on the page (all sizes are fractions of the page). */
    data class Photo(
        val bitmap: Bitmap,
        var x: Float = 0.5f,
        var y: Float = 0.5f,
        var w: Float = 0.55f,
        var rotation: Float = 0f,
        /** True once the person moved it by hand; a grid photo is not moved. */
        var moved: Boolean = false,
    ) {
        fun copy() = Photo(bitmap, x, y, w, rotation, moved)
    }

    /** Everything needed to draw the page away from the screen. */
    data class Layer(val grid: Boolean, val photos: List<Photo>)

    /**
     * The photographs of this sheet. The print screen and the full-screen view
     * share one list, so a picture moved in either place moves in both.
     */
    var photos: MutableList<Photo> = mutableListOf()
    var grid = true
        set(value) {
            field = value
            invalidate()
        }

    /** Called when a photo is added or removed, so the screen can update its hint. */
    var onChanged: (() -> Unit)? = null

    /** A tap without a drag: the screen uses it to open the full view. */
    var onTap: (() -> Unit)? = null
    var emptyText: String = ""
    private var dragDistance = 0f

    private val paper = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE }
    private val edge = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = resources.displayMetrics.density
        color = Color.parseColor("#33000000")
    }
    private val bitmapPaint = Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG)
    private val hintPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.parseColor("#8FA79A")
        textAlign = Paint.Align.CENTER
        textSize = 14f * resources.displayMetrics.scaledDensity
    }

    private var active: Photo? = null
    private var lastX = 0f
    private var lastY = 0f
    private var pinchSpan = 0f
    private var pinchAngle = 0f
    private var pinchWidth = 0f
    private var pinchRotation = 0f

    private val longPress = GestureDetector(
        context,
        object : GestureDetector.SimpleOnGestureListener() {
            override fun onLongPress(e: MotionEvent) {
                val page = pageRect()
                val photo = if (grid) hitGrid(page, e.x, e.y) else hit(page, e.x, e.y)
                if (photo != null) {
                    photos.remove(photo)
                    active = null
                    invalidate()
                    onChanged?.invoke()
                }
            }
        },
    )

    fun pageRect(): RectF {
        val pad = 14f * resources.displayMetrics.density
        val availW = (width - pad * 2).coerceAtLeast(1f)
        val availH = (height - pad * 2).coerceAtLeast(1f)
        var w = availW
        var h = w * 297f / 210f
        if (h > availH) {
            h = availH
            w = h * 210f / 297f
        }
        val left = (width - w) / 2f
        val top = (height - h) / 2f
        return RectF(left, top, left + w, top + h)
    }

    fun snapshot(): Layer = Layer(grid, photos.map { it.copy() })

    /**
     * «Свободно» starts from the grid, not from a pile: every picture keeps
     * the cell it had until the person actually moves it.
     */
    fun enterFreeFromGrid() {
        if (photos.isEmpty()) return
        photos.forEachIndexed { index, photo ->
            if (photo.moved) return@forEachIndexed
            val cell = gridCell(photos, index)
            photo.x = cell.centerX()
            photo.y = cell.centerY()
            photo.w = cell.width()
            photo.rotation = 0f
        }
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        val page = pageRect()
        canvas.drawRect(page, paper)
        drawLayer(canvas, page, Layer(grid, photos))
        if (photos.isEmpty() && emptyText.isNotEmpty()) {
            canvas.drawText(emptyText, page.centerX(), page.centerY(), hintPaint)
        }
        canvas.drawRect(page, edge)
    }

    private fun drawLayer(canvas: Canvas, page: RectF, layer: Layer) {
        if (layer.photos.isEmpty()) return
        if (layer.grid) drawGrid(canvas, page, layer.photos) else layer.photos.forEach {
            drawFree(canvas, page, it)
        }
    }

    private fun drawGrid(canvas: Canvas, page: RectF, list: List<Photo>) {
        val (cols, rows) = gridShape(list)
        val mx = page.width() * 0.03f
        val my = page.height() * 0.03f
        val gap = page.width() * 0.014f
        val cellW = (page.width() - mx * 2 - gap * (cols - 1)) / cols
        val cellH = (page.height() - my * 2 - gap * (rows - 1)) / rows
        list.forEachIndexed { index, photo ->
            val row = index / cols
            val col = index % cols
            val left = page.left + mx + col * (cellW + gap)
            val top = page.top + my + row * (cellH + gap)
            drawCrop(canvas, photo.bitmap, RectF(left, top, left + cellW, top + cellH))
        }
    }

    /** A cell is filled with the picture's middle: nothing is squeezed. */
    private fun drawCrop(canvas: Canvas, bitmap: Bitmap, cell: RectF) {
        if (bitmap.width == 0 || bitmap.height == 0) return
        val k = max(cell.width() / bitmap.width, cell.height() / bitmap.height)
        val dw = bitmap.width * k
        val dh = bitmap.height * k
        val dst = RectF(
            cell.centerX() - dw / 2,
            cell.centerY() - dh / 2,
            cell.centerX() + dw / 2,
            cell.centerY() + dh / 2,
        )
        canvas.save()
        canvas.clipRect(cell)
        canvas.drawBitmap(bitmap, null, dst, bitmapPaint)
        canvas.restore()
    }

    private fun drawFree(canvas: Canvas, page: RectF, photo: Photo) {
        val bitmap = photo.bitmap
        if (bitmap.width == 0 || bitmap.height == 0) return
        val cx = page.left + photo.x * page.width()
        val cy = page.top + photo.y * page.height()
        val w = photo.w * page.width()
        val h = w * bitmap.height / bitmap.width
        canvas.save()
        canvas.rotate(photo.rotation, cx, cy)
        canvas.drawBitmap(
            bitmap,
            null,
            RectF(cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2),
            bitmapPaint,
        )
        canvas.restore()
    }

    private fun hit(page: RectF, px: Float, py: Float): Photo? {
        for (photo in photos.asReversed()) {
            val bitmap = photo.bitmap
            if (bitmap.width == 0 || bitmap.height == 0) continue
            val cx = page.left + photo.x * page.width()
            val cy = page.top + photo.y * page.height()
            val w = photo.w * page.width()
            val h = w * bitmap.height / bitmap.width
            val dx = px - cx
            val dy = py - cy
            val rad = Math.toRadians(-photo.rotation.toDouble())
            val lx = dx * cos(rad) - dy * sin(rad)
            val ly = dx * sin(rad) + dy * cos(rad)
            if (abs(lx) <= w / 2 && abs(ly) <= h / 2) return photo
        }
        return null
    }

    private fun hitGrid(page: RectF, px: Float, py: Float): Photo? {
        val (cols, rows) = gridShape(photos)
        val mx = page.width() * 0.03f
        val my = page.height() * 0.03f
        val gap = page.width() * 0.014f
        val cellW = (page.width() - mx * 2 - gap * (cols - 1)) / cols
        val cellH = (page.height() - my * 2 - gap * (rows - 1)) / rows
        for (index in photos.indices) {
            val left = page.left + mx + (index % cols) * (cellW + gap)
            val top = page.top + my + (index / cols) * (cellH + gap)
            if (px >= left && px <= left + cellW && py >= top && py <= top + cellH) {
                return photos[index]
            }
        }
        return null
    }

    private fun span(event: MotionEvent): Float =        hypot(event.getX(0) - event.getX(1), event.getY(0) - event.getY(1))

    private fun angle(event: MotionEvent): Float =
        Math.toDegrees(
            atan2(
                (event.getY(1) - event.getY(0)).toDouble(),
                (event.getX(1) - event.getX(0)).toDouble(),
            ),
        ).toFloat()

    override fun onTouchEvent(event: MotionEvent): Boolean {
        longPress.onTouchEvent(event)
        if (grid) {
            // A grid is not draggable, but it must still answer a tap.
            if (event.actionMasked == MotionEvent.ACTION_UP) onTap?.invoke()
            return true
        }
        val page = pageRect()
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                active = hit(page, event.x, event.y)?.also {
                    // The touched picture comes forward.
                    photos.remove(it)
                    photos.add(it)
                    invalidate()
                }
                lastX = event.x
                lastY = event.y
                pinchSpan = 0f
                dragDistance = 0f
            }

            MotionEvent.ACTION_POINTER_DOWN -> {
                val photo = active ?: return true
                pinchSpan = span(event)
                pinchAngle = angle(event)
                pinchWidth = photo.w
                pinchRotation = photo.rotation
            }

            MotionEvent.ACTION_MOVE -> {
                val photo = active ?: return true
                dragDistance += kotlin.math.abs(event.x - lastX) + kotlin.math.abs(event.y - lastY)
                photo.moved = true
                if (event.pointerCount >= 2) {
                    val current = span(event)
                    if (pinchSpan > 0f && current > 0f) {
                        photo.w = (pinchWidth * current / pinchSpan).coerceIn(0.08f, 2.2f)
                    }
                    photo.rotation = pinchRotation + angle(event) - pinchAngle
                } else {
                    photo.x += (event.x - lastX) / page.width()
                    photo.y += (event.y - lastY) / page.height()
                    lastX = event.x
                    lastY = event.y
                }
                invalidate()
            }

            MotionEvent.ACTION_POINTER_UP -> {
                // After a pinch one finger stays down: continue from its place.
                val remaining = if (event.actionIndex == 0) 1 else 0
                lastX = event.getX(remaining)
                lastY = event.getY(remaining)
                pinchSpan = 0f
            }

            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                val tapped = event.actionMasked == MotionEvent.ACTION_UP &&
                    dragDistance < 12f * resources.displayMetrics.density
                active = null
                pinchSpan = 0f
                if (tapped) onTap?.invoke()
            }
        }
        return true
    }

    companion object {
        /**
         * The grid that crops the least: two landscape photos stack, two
         * portrait ones stand side by side, six spread into two columns.
         */
        fun gridShape(photos: List<Photo>): Pair<Int, Int> {
            val n = photos.size
            if (n <= 1) return 1 to 1
            val pageAspect = 297.0 / 210.0
            var best = 1 to n
            var bestScore = -1.0
            for (cols in 1..minOf(3, n)) {
                val rows = ceil(n.toDouble() / cols).toInt()
                val cellW = (1.0 - 0.06 - 0.014 * (cols - 1)) / cols
                val cellH = (pageAspect * (1.0 - 0.06) - 0.014 * (rows - 1)) / rows
                val cellAspect = cellW / cellH
                var visible = 0.0
                for (photo in photos) {
                    val aspect = photo.bitmap.width.toDouble() /
                        photo.bitmap.height.coerceAtLeast(1)
                    visible += minOf(cellAspect, aspect) / maxOf(cellAspect, aspect)
                }
                val score = visible / n - 0.18 * (cols * rows - n)
                if (score > bestScore) {
                    bestScore = score
                    best = cols to rows
                }
            }
            return best
        }

        /** Where the grid puts this photo, as fractions of the page. */
        fun gridCell(photos: List<Photo>, index: Int): RectF {
            val (cols, rows) = gridShape(photos)
            val mx = 0.03f
            val my = 0.03f
            val gapX = 0.014f
            val gapY = 0.014f * 210f / 297f
            val cellW = (1f - mx * 2 - gapX * (cols - 1)) / cols
            val cellH = (1f - my * 2 - gapY * (rows - 1)) / rows
            val left = mx + (index % cols) * (cellW + gapX)
            val top = my + (index / cols) * (cellH + gapY)
            return RectF(left, top, left + cellW, top + cellH)
        }

        /** Draw a saved layer onto any canvas and page, screen or PDF. */
        fun drawLayer(canvas: Canvas, page: RectF, layer: Layer) {
            val paints = Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG)
            if (layer.photos.isEmpty()) return
            if (layer.grid) {
                val (cols, rows) = gridShape(layer.photos)
                val mx = page.width() * 0.03f
                val my = page.height() * 0.03f
                val gap = page.width() * 0.014f
                val cellW = (page.width() - mx * 2 - gap * (cols - 1)) / cols
                val cellH = (page.height() - my * 2 - gap * (rows - 1)) / rows
                layer.photos.forEachIndexed { index, photo ->
                    val bitmap = photo.bitmap
                    if (bitmap.width == 0 || bitmap.height == 0) return@forEachIndexed
                    val left = page.left + mx + (index % cols) * (cellW + gap)
                    val top = page.top + my + (index / cols) * (cellH + gap)
                    val cell = RectF(left, top, left + cellW, top + cellH)
                    val k = max(cell.width() / bitmap.width, cell.height() / bitmap.height)
                    val dw = bitmap.width * k
                    val dh = bitmap.height * k
                    val dst = RectF(
                        cell.centerX() - dw / 2,
                        cell.centerY() - dh / 2,
                        cell.centerX() + dw / 2,
                        cell.centerY() + dh / 2,
                    )
                    canvas.save()
                    canvas.clipRect(cell)
                    canvas.drawBitmap(bitmap, null, dst, paints)
                    canvas.restore()
                }
            } else {
                layer.photos.forEach { photo ->
                    val bitmap = photo.bitmap
                    if (bitmap.width == 0 || bitmap.height == 0) return@forEach
                    val cx = page.left + photo.x * page.width()
                    val cy = page.top + photo.y * page.height()
                    val w = photo.w * page.width()
                    val h = w * bitmap.height / bitmap.width
                    canvas.save()
                    canvas.rotate(photo.rotation, cx, cy)
                    canvas.drawBitmap(
                        bitmap,
                        null,
                        RectF(cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2),
                        paints,
                    )
                    canvas.restore()
                }
            }
        }

        /** The page as a picture for the gallery, at the chosen width. */
        fun render(layer: Layer, width: Int): Bitmap {
            val height = (width * 297f / 210f).roundToInt()
            val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            val canvas = Canvas(bitmap)
            canvas.drawColor(Color.WHITE)
            drawLayer(canvas, RectF(0f, 0f, width.toFloat(), height.toFloat()), layer)
            return bitmap
        }
    }
}
