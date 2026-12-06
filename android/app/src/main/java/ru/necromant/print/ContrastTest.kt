package ru.necromant.print

import android.content.Context
import android.widget.Toast

/**
 * The contrast sheet is a PDF shipped with the app: the very file that was
 * checked on paper. Drawing it in code produced a page whose cells overlapped
 * and whose pale patches went black, so the file is printed instead — one
 * layout for the phone, the computer and the paper.
 */
object ContrastTest {

    private const val ASSET = "contrast-universal.pdf"

    /** Blocking: call from a worker thread. Returns "" when the job went out. */
    fun print(context: Context, host: String): String {
        val pdf = try {
            context.assets.open(ASSET).use { it.readBytes() }
        } catch (e: Exception) {
            return context.getString(R.string.ct_failed, e.message ?: context.getString(R.string.print_error))
        }
        // The gamma is already baked into every cell: no extra contrast.
        return CaptPrint.printPdf(
            context,
            pdf,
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
