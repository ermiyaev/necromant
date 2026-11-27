package ru.necromant.print

import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorMatrix
import android.graphics.ColorMatrixColorFilter
import android.graphics.Paint
import android.graphics.RectF
import kotlin.math.min

/** Draws the sheet itself: white paper, the picture laid on it the way it will print. */
object SheetRenderer {
    /** The preview bitmap already carries the print gamma; only grey is here. */
    private val grayFilter = ColorMatrixColorFilter(ColorMatrix().apply { setSaturation(0f) })

    /** The sheet has the proportions of A4 and lies the way the job asks. */
    fun pageRect(width: Float, height: Float, landscape: Boolean): RectF {
        val ratio = if (landscape) 842f / 595f else 595f / 842f
        var w = width
        var h = w / ratio
        if (h > height) {
            h = height
            w = h * ratio
        }
        val left = (width - w) / 2f
        val top = (height - h) / 2f
        return RectF(left, top, left + w, top + h)
    }

    fun draw(canvas: Canvas, page: RectF, state: SheetState) {
        canvas.drawRect(page, Paint().apply { color = Color.WHITE })
        val bitmap = state.bitmap ?: return
        if (bitmap.width == 0 || bitmap.height == 0) return

        canvas.save()
        canvas.clipRect(page)
        val paint = Paint(Paint.FILTER_BITMAP_FLAG).apply {
            if (state.gray) colorFilter = grayFilter
        }
        val turned = state.rotation % 180 != 0
        val shownW = if (turned) bitmap.height else bitmap.width
        val shownH = if (turned) bitmap.width else bitmap.height
        val fit = min(page.width() / shownW, page.height() / shownH) * state.scale
        canvas.translate(
            page.centerX() + state.dx * page.width(),
            page.centerY() + state.dy * page.height(),
        )
        canvas.rotate(state.rotation.toFloat())
        canvas.scale(fit, fit)
        canvas.drawBitmap(bitmap, -bitmap.width / 2f, -bitmap.height / 2f, paint)
        canvas.restore()
    }
}
