package ru.necromant.print

import android.content.Context
import android.graphics.Color
import android.graphics.Paint
import android.graphics.pdf.PdfDocument
import android.widget.Toast
import java.io.ByteArrayOutputStream

/**
 * The universal contrast sheet: ten identical cells in two columns, different
 * only in gamma (60-400 %). A person prints it once, finds the cell where every
 * element survives — pale patches, faint text, hairlines, single dots — while
 * the field stays clean, and puts that percentage on the contrast slider. No
 * helper is needed, and it works on any printer, not just this one.
 */
object ContrastTest {

    val LEVELS = intArrayOf(60, 90, 120, 160, 200, 240, 280, 320, 360, 400)
    private val WEDGE = intArrayOf(185, 200, 215, 225, 235, 245)

    /** Blocking: call from a worker thread. Returns "" when the job went out. */
    fun print(context: Context, host: String): String {
        val document = PdfDocument()
        val page = document.startPage(PdfDocument.PageInfo.Builder(595, 842, 1).create())
        val canvas = page.canvas
        canvas.drawColor(Color.WHITE)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)

        paint.color = Color.BLACK
        paint.textSize = 14f
        paint.style = Paint.Style.FILL
        canvas.drawText("Тест контраста · Necromant", 20f, 26f, paint)
        paint.textSize = 8.2f
        canvas.drawText(
            "Клетки одинаковые, отличается только гамма. Найдите ту, где видны все элементы:",
            20f,
            38f,
            paint,
        )
        canvas.drawText(
            "светлые квадраты, бледный текст, волосяные линии и одиночные точки, а поле остаётся чистым.",
            20f,
            48f,
            paint,
        )
        canvas.drawText(
            "Поставьте этот процент на ползунке «Контраст». Если таких клеток две — берите меньшую.",
            20f,
            58f,
            paint,
        )

        val top = 842f - 68f
        val bottom = 24f
        val cellW = (595f - 40f - 10f) / 2f
        val cellH = (top - bottom - 6f * 4f) / 5f
        LEVELS.forEachIndexed { i, level ->
            val col = i / 5
            val row = i % 5
            val x = 20f + col * (cellW + 10f)
            val y = top - (row + 1) * cellH - row * 6f
            cell(canvas, paint, x, y, cellW, cellH, i + 1, level)
        }

        document.finishPage(page)
        val out = ByteArrayOutputStream()
        document.writeTo(out)
        document.close()
        return CaptPrint.printPdf(
            context,
            out.toByteArray(),
            host,
            listOf(1..1),
            "text",
            100,
        ) { _, _ -> }
    }

    private fun shade(base: Int, percent: Int, paint: Paint) {
        val v = (base / 255.0).coerceIn(0.0, 1.0)
        val g = (255.0 * Math.pow(v, percent / 100.0)).toInt().coerceIn(0, 255)
        paint.color = Color.rgb(g, g, g)
    }

    private fun cell(
        canvas: android.graphics.Canvas,
        paint: Paint,
        x: Float,
        y: Float,
        w: Float,
        h: Float,
        n: Int,
        level: Int,
    ) {
        paint.style = Paint.Style.FILL
        paint.color = Color.BLACK
        paint.textSize = 11f
        canvas.drawText("$n.  $level %", x, y + h - 14f, paint)

        // Tone ladder: how pale a patch still reaches the paper.
        paint.textSize = 5.5f
        WEDGE.forEachIndexed { i, base ->
            val px = x + i * 40f
            shade(base, level, paint)
            canvas.drawRect(px, y + h - 40f, px + 36f, y + h - 24f, paint)
            paint.style = Paint.Style.STROKE
            paint.color = Color.rgb(217, 217, 217)
            paint.strokeWidth = 0.2f
            canvas.drawRect(px, y + h - 40f, px + 36f, y + h - 24f, paint)
            paint.style = Paint.Style.FILL
            paint.color = Color.rgb(64, 64, 64)
            canvas.drawText(base.toString(), px + 12f, y + h - 17f, paint)
        }

        // Pale text at two levels.
        paint.textSize = 8f
        shade(215, level, paint)
        canvas.drawText("Съешь ещё этих мягких булок", x, y + h - 52f, paint)
        shade(228, level, paint)
        canvas.drawText("бледная ручка: цитрус? экземпляр!", x, y + h - 62f, paint)

        // Hairlines.
        paint.style = Paint.Style.STROKE
        for ((k, width) in floatArrayOf(0.25f, 0.5f, 0.9f).withIndex()) {
            shade(210, level, paint)
            paint.strokeWidth = width
            val yy = y + h - 72f - k * 5f
            canvas.drawLine(x, yy, x + w - 8f, yy, paint)
        }

        // Pixel row and three isolated dots.
        paint.style = Paint.Style.FILL
        shade(220, level, paint)
        for (i in 0 until 24) {
            canvas.drawRect(x + i * 7f, y + h - 90f, x + i * 7f + 1f, y + h - 89f, paint)
        }
        for ((k, size) in floatArrayOf(0.5f, 0.9f, 1.5f).withIndex()) {
            canvas.drawCircle(x + 190f + k * 16f, y + h - 90f, size / 2f, paint)
        }

        // Gradient and a near-white patch: the first speckle in the paper.
        val gw = w - 16f
        for (i in 0 until 50) {
            shade((165 + i / 50f * 80).toInt(), level, paint)
            canvas.drawRect(
                x + i * gw / 50f,
                y + h - 118f,
                x + i * gw / 50f + gw / 50f + 0.4f,
                y + h - 106f,
                paint,
            )
        }
        shade(238, level, paint)
        canvas.drawRect(x, y + h - 132f, x + 60f, y + h - 122f, paint)
        paint.color = Color.rgb(64, 64, 64)
        paint.textSize = 5.5f
        canvas.drawText("почти белое", x + 66f, y + h - 123f, paint)

        paint.style = Paint.Style.STROKE
        paint.color = Color.rgb(204, 204, 204)
        paint.strokeWidth = 0.3f
        canvas.drawRect(x - 4f, y - 2f, x + w - 4f, y + h - 6f, paint)
        paint.style = Paint.Style.FILL
    }

    /** Runs the sheet in the background and reports through a toast. */
    fun start(context: Context, host: String, prepared: Int, sent: Int, failed: Int) {
        Toast.makeText(context, prepared, Toast.LENGTH_SHORT).show()
        Thread {
            val answer = try {
                print(context, host)
            } catch (e: Exception) {
                e.message ?: ""
            }
            val text = if (answer.isEmpty()) sent else failed
            android.os.Handler(context.mainLooper).post {
                Toast.makeText(context, text, Toast.LENGTH_LONG).show()
            }
        }.start()
    }
}
