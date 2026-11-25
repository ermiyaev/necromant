package ru.necromant.print

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.util.AttributeSet
import android.view.View

/**
 * The two ways of printing, drawn as a small diagram: boxes with pictograms and
 * either a dotted radio link or a solid cable between them.
 */
class ModeSchemeView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
) : View(context, attrs) {

    var direct: Boolean = false
        set(value) {
            field = value
            invalidate()
        }

    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = dp(2f)
        strokeCap = Paint.Cap.ROUND
    }
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val label = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textSize = dp(12f)
        textAlign = Paint.Align.LEFT
    }
    private val link = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textSize = dp(10f)
        textAlign = Paint.Align.CENTER
    }

    private enum class Kind { PHONE, ROUTER, COMPUTER, PRINTER }

    private fun dp(value: Float): Float = value * resources.displayMetrics.density

    override fun onDraw(canvas: Canvas) {
        val accent = context.getColor(R.color.accent)
        val muted = context.getColor(R.color.muted)
        stroke.color = accent
        val night = (context.resources.configuration.uiMode and
            android.content.res.Configuration.UI_MODE_NIGHT_MASK) ==
            android.content.res.Configuration.UI_MODE_NIGHT_YES
        label.color = if (night) Color.WHITE else Color.BLACK
        link.color = muted

        val nodes = if (direct) {
            listOf(Kind.PHONE to "Телефон", Kind.ROUTER to "Роутер", Kind.PRINTER to "Принтер")
        } else {
            listOf(
                Kind.PHONE to "Телефон",
                Kind.ROUTER to "Роутер",
                Kind.COMPUTER to "Компьютер",
                Kind.PRINTER to "Принтер",
            )
        }
        val top = dp(14f)
        val box = dp(44f)
        val gap = (height - top * 2 - box * nodes.size) / (nodes.size - 1).coerceAtLeast(1)
        val left = dp(28f)

        nodes.forEachIndexed { index, (kind, name) ->
            val y = top + index * (box + gap)
            val rect = RectF(left, y, left + box, y + box)
            fill.color = context.getColor(R.color.accent_soft)
            canvas.drawRoundRect(rect, dp(10f), dp(10f), fill)
            stroke.strokeWidth = dp(1.6f)
            drawIcon(canvas, kind, rect, accent)
            canvas.drawText(name, rect.right + dp(14f), rect.centerY() + dp(4f), label)

            if (index < nodes.size - 1) {
                val fromY = rect.bottom + dp(4f)
                val toY = rect.bottom + gap - dp(4f)
                val x = rect.centerX()
                val wireless = kind == Kind.PHONE
                stroke.strokeWidth = dp(1.6f)
                if (wireless) {
                    val dash = dp(3f)
                    var yy = fromY
                    while (yy < toY) {
                        canvas.drawLine(x, yy, x, (yy + dash).coerceAtMost(toY), stroke)
                        yy += dash * 2
                    }
                } else {
                    canvas.drawLine(x, fromY, x, toY, stroke)
                }
                canvas.drawText(
                    if (wireless) "Wi-Fi" else "кабель",
                    x + dp(10f),
                    (fromY + toY) / 2f + dp(3f),
                    link,
                )
            }
        }
    }

    private fun drawIcon(canvas: Canvas, kind: Kind, box: RectF, color: Int) {
        stroke.color = color
        val cx = box.centerX()
        val cy = box.centerY()
        when (kind) {
            Kind.PHONE -> {
                val w = dp(14f)
                val h = dp(22f)
                canvas.drawRoundRect(
                    RectF(cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2),
                    dp(3f), dp(3f), stroke,
                )
                canvas.drawLine(cx - dp(3f), cy - h / 2 + dp(2.5f), cx + dp(3f), cy - h / 2 + dp(2.5f), stroke)
            }
            Kind.ROUTER -> {
                val w = dp(24f)
                val h = dp(10f)
                canvas.drawRoundRect(
                    RectF(cx - w / 2, cy - h / 2 + dp(3f), cx + w / 2, cy + h / 2 + dp(3f)),
                    dp(2f), dp(2f), stroke,
                )
                canvas.drawLine(cx - w / 2 + dp(4f), cy - h / 2 + dp(3f), cx - w / 2 + dp(4f), cy - h / 2 - dp(4f), stroke)
                canvas.drawLine(cx + w / 2 - dp(4f), cy - h / 2 + dp(3f), cx + w / 2 - dp(4f), cy - h / 2 - dp(4f), stroke)
            }
            Kind.COMPUTER -> {
                val w = dp(24f)
                val h = dp(15f)
                canvas.drawRoundRect(
                    RectF(cx - w / 2, cy - h / 2 - dp(2f), cx + w / 2, cy + h / 2 - dp(2f)),
                    dp(2f), dp(2f), stroke,
                )
                canvas.drawLine(cx, cy + h / 2 - dp(2f), cx, cy + h / 2 + dp(2f), stroke)
                canvas.drawLine(cx - dp(5f), cy + h / 2 + dp(2f), cx + dp(5f), cy + h / 2 + dp(2f), stroke)
            }
            Kind.PRINTER -> {
                val w = dp(24f)
                val h = dp(12f)
                canvas.drawRoundRect(
                    RectF(cx - w / 2, cy - dp(2f), cx + w / 2, cy + h),
                    dp(2f), dp(2f), stroke,
                )
                val sheet = Path().apply {
                    addRect(cx - dp(8f), cy - dp(11f), cx + dp(8f), cy - dp(2f), Path.Direction.CW)
                }
                canvas.drawPath(sheet, stroke)
            }
        }
    }
}
