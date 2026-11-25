package ru.necromant.print

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.util.AttributeSet
import android.view.GestureDetector
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.View

/**
 * The sheet as it will leave the printer: white A4, the picture on it in grey,
 * the way the settings put it. Drag to move, pinch to scale, tap to open large.
 */
class SheetPreviewView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
) : View(context, attrs) {

    var state: SheetState? = null
        set(value) {
            field = value
            invalidate()
        }

    /** False for a PDF: its pages are laid out by the computer, so gestures would lie. */
    var interactive = true
    var onTap: (() -> Unit)? = null

    private val paper = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE }
    private val edge = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = resources.displayMetrics.density
        color = Color.parseColor("#33000000")
    }

    private val scaler = ScaleGestureDetector(
        context,
        object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
            override fun onScale(detector: ScaleGestureDetector): Boolean {
                val s = state ?: return false
                if (!interactive) return false
                s.scale = (s.scale * detector.scaleFactor).coerceIn(0.15f, 4f)
                s.touch()
                return true
            }
        },
    )

    private val gestures = GestureDetector(
        context,
        object : GestureDetector.SimpleOnGestureListener() {
            override fun onDown(e: MotionEvent): Boolean = true

            override fun onScroll(
                first: MotionEvent?,
                current: MotionEvent,
                dx: Float,
                dy: Float,
            ): Boolean {
                val s = state ?: return false
                if (!interactive) return false
                val page = pageRect()
                if (page.width() <= 0f || page.height() <= 0f) return false
                s.dx = (s.dx - dx / page.width()).coerceIn(-1f, 1f)
                s.dy = (s.dy - dy / page.height()).coerceIn(-1f, 1f)
                s.touch()
                return true
            }

            override fun onSingleTapConfirmed(e: MotionEvent): Boolean {
                onTap?.invoke()
                return true
            }
        },
    )

    private fun pageRect() = SheetRenderer.pageRect(
        width.toFloat(),
        height.toFloat(),
        state?.landscape == true,
    )

    override fun onDraw(canvas: Canvas) {
        val s = state
        val page = pageRect()
        canvas.drawRect(page, paper)
        if (s != null) {
            SheetRenderer.draw(canvas, page, s)
        }
        canvas.drawRect(page, edge)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        scaler.onTouchEvent(event)
        gestures.onTouchEvent(event)
        return true
    }
}
