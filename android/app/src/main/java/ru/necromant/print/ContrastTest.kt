package ru.necromant.print

import android.content.Context
import android.graphics.Color
import android.graphics.Paint
import android.graphics.pdf.PdfDocument
import android.widget.Toast
import java.io.ByteArrayOutputStream

/**
 * The contrast test sheet: five wide bands, the same content at five print
 * contrasts, drawn for the purpose instead of shrinking someone's scan. Each
 * band has a pangram, pale pencil, hairlines, a gradient, a pixel grid and
 * isolated dots, so it is obvious where faint strokes survive and where the
 * paper starts to speckle.
 */
object ContrastTest {

    val LEVELS = intArrayOf(70, 85, 100, 120, 140)

    /** Blocking: call from a worker thread. Returns "" when the job went out. */
    fun print(context: Context, host: String): String {
        val document = PdfDocument()
        val page = document.startPage(PdfDocument.PageInfo.Builder(595, 842, 1).create())
        val canvas = page.canvas
        canvas.drawColor(Color.WHITE)
        val band = 842f / LEVELS.size
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        LEVELS.forEachIndexed { i, level ->
            val top = i * band
            fun grey(base: Int): Int {
                val g = CaptPrint.gammaByte(base, level)
                return Color.rgb(g, g, g)
            }

            paint.style = Paint.Style.FILL
            paint.color = Color.BLACK
            paint.textSize = 15f
            canvas.drawText("Контраст $level", 22f, top + 20f, paint)

            // The classic Russian pangram: every letter, ordinary text.
            paint.color = grey(120)
            paint.textSize = 13f
            canvas.drawText("Съешь ещё этих мягких французских булок, да выпей чаю.", 22f, top + 40f, paint)
            paint.textSize = 10f
            canvas.drawText("В чащах юга жил бы цитрус? Да, но фальшивый экземпляр!", 22f, top + 55f, paint)

            // Pale pencil, the first thing to vanish on a laser printer.
            paint.color = grey(205)
            paint.textSize = 12f
            canvas.drawText("бледная ручка: Широкая электрификация южных губерний", 22f, top + 72f, paint)

            // Hairlines of four thicknesses.
            paint.style = Paint.Style.STROKE
            paint.color = grey(185)
            for ((k, width) in floatArrayOf(0.3f, 0.6f, 1.1f, 2f).withIndex()) {
                paint.strokeWidth = width
                canvas.drawLine(22f, top + 86f + k * 7f, 570f, top + 86f + k * 7f, paint)
            }

            // A short gradient: shows banding.
            paint.style = Paint.Style.FILL
            var x = 22f
            while (x < 400f) {
                val v = (150 + (x - 22f) / 378f * 100f).toInt()
                paint.color = grey(v)
                canvas.drawRect(x, top + 118f, x + 10f, top + 132f, paint)
                x += 10f
            }

            // A pixel grid: single dots and thin lines must survive too.
            paint.color = grey(170)
            for (row in 0 until 4) {
                for (col in 0 until 20) {
                    val px = 22f + col * 9f
                    val py = top + 140f + row * 9f
                    canvas.drawRect(px, py, px + 1.5f, py + 1.5f, paint)
                }
            }
            // Isolated dots of 2, 3 and 4 dots at 600 dpi, far apart.
            paint.color = grey(160)
            for ((k, size) in floatArrayOf(0.5f, 0.8f, 1.2f, 1.8f).withIndex()) {
                val px = 230f + k * 26f
                canvas.drawRect(px, top + 142f, px + size, top + 142f + size, paint)
            }
            paint.textSize = 9f
            paint.color = grey(200)
            canvas.drawText("сетка 1.5 pt · точки 0.5–1.8 pt", 230f, top + 172f, paint)

            if (i < LEVELS.size - 1) {
                paint.color = Color.rgb(200, 200, 200)
                paint.strokeWidth = 0.5f
                canvas.drawLine(18f, top + band - 4f, 577f, top + band - 4f, paint)
            }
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
