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
 * One route of printing, drawn as a row: a phone, a router, maybe a computer and
 * the printer, joined by a dotted radio link or a solid cable. Two of these sit
 * in the settings, each under its own choice.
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

    /** The cable route: phone, OTG adapter, printer. */
    var usb: Boolean = false
        set(value) {
            field = value
            invalidate()
        }

    /** The chosen route is drawn bright, the other one faded. */
    var active: Boolean = true
        set(value) {
            field = value
            invalidate()
        }

    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = dp(1.6f)
        strokeCap = Paint.Cap.ROUND
    }
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val label = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textSize = dp(10f)
        textAlign = Paint.Align.CENTER
    }
    private val link = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textSize = dp(9f)
        textAlign = Paint.Align.CENTER
    }

    private enum class Kind { PHONE, OTG, ROUTER, COMPUTER, PRINTER }

    private fun dp(value: Float): Float = value * resources.displayMetrics.density

    /** A colour from the current theme, so a forced dark theme works too. */
    private fun themeColor(attr: Int, fallback: Int): Int {
        val values = context.obtainStyledAttributes(intArrayOf(attr))
        return try {
            values.getColor(0, fallback)
        } finally {
            values.recycle()
        }
    }

    override fun onDraw(canvas: Canvas) {
        val accent = themeColor(R.attr.accent, Color.GRAY)
        val muted = themeColor(R.attr.muted, Color.GRAY)
        val soft = themeColor(R.attr.accentSoft, Color.LTGRAY)
        val alpha = if (active) 255 else 80
        stroke.color = accent
        stroke.alpha = alpha
        label.color = themeColor(android.R.attr.textColorPrimary, Color.BLACK)
        label.alpha = alpha
        link.color = muted
        link.alpha = alpha

        val phone = context.getString(R.string.scheme_phone)
        val router = context.getString(R.string.scheme_router)
        val computer = context.getString(R.string.scheme_computer)
        val printer = context.getString(R.string.scheme_printer)
        val nodes = if (usb) {
            listOf(Kind.PHONE to phone, Kind.OTG to "OTG", Kind.PRINTER to printer)
        } else if (direct) {
            listOf(Kind.PHONE to phone, Kind.ROUTER to router, Kind.PRINTER to printer)
        } else {
            listOf(
                Kind.PHONE to phone,
                Kind.ROUTER to router,
                Kind.COMPUTER to computer,
                Kind.PRINTER to printer,
            )
        }

        val margin = dp(8f)
        val size = dp(36f)
        val gap = (width - margin * 2 - size * nodes.size) / (nodes.size - 1).coerceAtLeast(1)
        val cy = height / 2f - dp(4f)

        nodes.forEachIndexed { index, (kind, name) ->
            val left = margin + index * (size + gap)
            val box = RectF(left, cy - size / 2, left + size, cy + size / 2)
            fill.color = soft
            fill.alpha = if (active) 255 else 90
            canvas.drawRoundRect(box, dp(9f), dp(9f), fill)
            stroke.alpha = alpha
            drawIcon(canvas, kind, box, accent, alpha)
            label.alpha = alpha
            canvas.drawText(name, box.centerX(), box.bottom + dp(14f), label)

            if (index < nodes.size - 1) {
                val fromX = box.right + dp(2f)
                val toX = fromX + gap - dp(4f)
                val wireless = kind == Kind.PHONE && !usb
                if (wireless) {
                    val dash = dp(2.5f)
                    var xx = fromX
                    while (xx < toX) {
                        canvas.drawLine(xx, cy, (xx + dash).coerceAtMost(toX), cy, stroke)
                        xx += dash * 2
                    }
                } else {
                    canvas.drawLine(fromX, cy, toX, cy, stroke)
                }
                link.alpha = alpha
                canvas.drawText(
                    if (wireless) "Wi-Fi" else context.getString(R.string.scheme_cable),
                    (fromX + toX) / 2f,
                    cy - dp(7f),
                    link,
                )
            }
        }
    }

    private fun drawIcon(canvas: Canvas, kind: Kind, box: RectF, color: Int, alpha: Int) {
        stroke.color = color
        stroke.alpha = alpha
        val cx = box.centerX()
        val cy = box.centerY()
        when (kind) {
            Kind.PHONE -> {
                val w = dp(11f)
                val h = dp(19f)
                canvas.drawRoundRect(
                    RectF(cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2),
                    dp(3f), dp(3f), stroke,
                )
            }
            Kind.ROUTER -> {
                val w = dp(20f)
                val h = dp(8f)
                canvas.drawRoundRect(
                    RectF(cx - w / 2, cy - h / 2 + dp(2f), cx + w / 2, cy + h / 2 + dp(2f)),
                    dp(2f), dp(2f), stroke,
                )
                canvas.drawLine(cx - w / 2 + dp(3f), cy - h / 2 + dp(2f), cx - w / 2 + dp(3f), cy - h / 2 - dp(3f), stroke)
                canvas.drawLine(cx + w / 2 - dp(3f), cy - h / 2 + dp(2f), cx + w / 2 - dp(3f), cy - h / 2 - dp(3f), stroke)
            }
            Kind.COMPUTER -> {
                val w = dp(20f)
                val h = dp(13f)
                canvas.drawRoundRect(
                    RectF(cx - w / 2, cy - h / 2 - dp(2f), cx + w / 2, cy + h / 2 - dp(2f)),
                    dp(2f), dp(2f), stroke,
                )
                canvas.drawLine(cx, cy + h / 2 - dp(2f), cx, cy + h / 2 + dp(1f), stroke)
                canvas.drawLine(cx - dp(4f), cy + h / 2 + dp(1f), cx + dp(4f), cy + h / 2 + dp(1f), stroke)
            }
            Kind.OTG -> {
                // A short adapter: a body with a plug on one side and a socket
                // on the other.
                val w = dp(16f)
                val h = dp(9f)
                canvas.drawRoundRect(
                    RectF(cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2),
                    dp(2f), dp(2f), stroke,
                )
                canvas.drawLine(cx - w / 2, cy, cx - w / 2 - dp(4f), cy, stroke)
                canvas.drawRect(cx + w / 2, cy - h / 4, cx + w / 2 + dp(4f), cy + h / 4, stroke)
            }
            Kind.PRINTER -> {
                val w = dp(20f)
                val h = dp(10f)
                canvas.drawRoundRect(
                    RectF(cx - w / 2, cy - dp(1f), cx + w / 2, cy + h),
                    dp(2f), dp(2f), stroke,
                )
                val sheet = Path().apply {
                    addRect(cx - dp(6f), cy - dp(9f), cx + dp(6f), cy - dp(1f), Path.Direction.CW)
                }
                canvas.drawPath(sheet, stroke)
            }
        }
    }
}
