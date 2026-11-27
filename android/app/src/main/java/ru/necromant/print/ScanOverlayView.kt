package ru.necromant.print

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.util.AttributeSet
import android.view.View

/**
 * The live document outline over the viewfinder. It shares the camera texture's
 * size and rotation, so the quad follows the picture exactly and the preview
 * window does the cropping for both.
 */
class ScanOverlayView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
) : View(context, attrs) {

    private val quad = FloatArray(8)
    private var hasQuad = false
    private var stable = false

    private val density = resources.displayMetrics.density
    private val frame = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 2.5f * density
        strokeJoin = Paint.Join.ROUND
        strokeCap = Paint.Cap.ROUND
    }
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val dot = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val ring = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 1.5f * density
        color = Color.WHITE
    }

    /** Corners as picture fractions, clockwise from the top-left. */
    fun setQuad(corners: FloatArray?, steady: Boolean) {
        if (corners == null || corners.size != 8) {
            if (!hasQuad) return
            hasQuad = false
        } else {
            corners.copyInto(quad)
            hasQuad = true
        }
        stable = steady
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        if (!hasQuad || width <= 0 || height <= 0) return
        val color = Color.parseColor(if (stable) "#57D08D" else "#FFC400")
        frame.color = color
        fill.color = Color.argb(26, Color.red(color), Color.green(color), Color.blue(color))
        dot.color = color

        val path = Path()
        for (i in 0 until 4) {
            val x = quad[i * 2] * width
            val y = quad[i * 2 + 1] * height
            if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
        }
        path.close()
        canvas.drawPath(path, fill)
        canvas.drawPath(path, frame)
        for (i in 0 until 4) {
            val x = quad[i * 2] * width
            val y = quad[i * 2 + 1] * height
            canvas.drawCircle(x, y, 5f * density, dot)
            canvas.drawCircle(x, y, 5f * density, ring)
        }
    }
}
