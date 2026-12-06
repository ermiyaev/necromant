package ru.necromant.print

import java.io.ByteArrayOutputStream
import java.net.HttpURLConnection
import java.net.URL
import android.content.Context

/**
 * The same IPP request the desktop receiver answers: a Print-Job with one PDF.
 * No library is needed — the message is a few tagged attributes and the file.
 */
object Ipp {
    /** What the print screen chose for this one job. */
    data class Options(
        val copies: Int = 1,
        val pages: List<IntRange> = emptyList(),
        val landscape: Boolean = false,
        val quality: String = "photo",
    )

    private fun attr(tag: Int, name: String, value: ByteArray): ByteArray {
        val nameBytes = name.toByteArray(Charsets.UTF_8)
        val out = ByteArrayOutputStream()
        out.write(tag)
        out.write((nameBytes.size shr 8) and 0xFF)
        out.write(nameBytes.size and 0xFF)
        out.write(nameBytes)
        out.write((value.size shr 8) and 0xFF)
        out.write(value.size and 0xFF)
        out.write(value)
        return out.toByteArray()
    }

    private fun text(tag: Int, name: String, value: String): ByteArray =
        attr(tag, name, value.toByteArray(Charsets.UTF_8))

    private fun number(tag: Int, name: String, value: Int): ByteArray = attr(
        tag,
        name,
        byteArrayOf(
            (value ushr 24).toByte(),
            (value ushr 16).toByte(),
            (value ushr 8).toByte(),
            value.toByte(),
        ),
    )

    private fun range(name: String, from: Int, to: Int): ByteArray = attr(
        0x33,
        name,
        byteArrayOf(
            (from ushr 24).toByte(), (from ushr 16).toByte(), (from ushr 8).toByte(), from.toByte(),
            (to ushr 24).toByte(), (to ushr 16).toByte(), (to ushr 8).toByte(), to.toByte(),
        ),
    )

    fun buildJob(
        host: String,
        port: Int,
        pdf: ByteArray,
        name: String,
        options: Options = Options(),
    ): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(0x02); out.write(0x00)          // IPP 2.0
        out.write(0x00); out.write(0x02)          // Print-Job
        out.write(byteArrayOf(0, 0, 0, 1))        // request-id
        out.write(0x01)                           // operation attributes
        out.write(text(0x47, "attributes-charset", "utf-8"))
        out.write(text(0x48, "attributes-natural-language", "ru"))
        out.write(text(0x45, "printer-uri", "ipp://$host:$port/ipp/print"))
        out.write(text(0x42, "job-name", name))
        out.write(text(0x49, "document-format", "application/pdf"))
        if (options.copies > 1) out.write(number(0x21, "copies", options.copies))
        options.pages.forEach { out.write(range("page-ranges", it.first, it.last)) }
        out.write(number(0x23, "orientation-requested", if (options.landscape) 4 else 3))
        out.write(
            number(
                0x23,
                "print-quality",
                when (options.quality) {
                    "draft" -> 3
                    "text" -> 4
                    else -> 5
                },
            ),
        )
        out.write(0x03)                           // end of attributes
        out.write(pdf)
        return out.toByteArray()
    }

    /** `null` when the page was accepted, otherwise a human-readable reason. */
    fun send(
        context: Context,
        host: String,
        port: Int,
        pdf: ByteArray,
        name: String,
        options: Options = Options(),
    ): String? {
        if (host.isBlank()) return context.getString(R.string.ipp_no_host)
        if (port == 9100) {
            return context.getString(R.string.ipp_port)
        }
        return try {
            val url = URL("http://$host:$port/ipp/print")
            val conn = url.openConnection() as HttpURLConnection
            conn.requestMethod = "POST"
            conn.doOutput = true
            conn.connectTimeout = 6000
            conn.readTimeout = 60000
            conn.setRequestProperty("Content-Type", "application/ipp")
            val body = buildJob(host, port, pdf, name, options)
            conn.setFixedLengthStreamingMode(body.size)
            conn.outputStream.use { it.write(body) }
            val code = conn.responseCode
            val reply = conn.inputStream.use { it.readBytes() }
            conn.disconnect()
            when {
                code != 200 -> context.getString(R.string.ipp_code, code)
                reply.size >= 4 && (reply[2].toInt() != 0 || reply[3].toInt() != 0) ->
                    context.getString(R.string.ipp_refused, reply[2].toInt(), reply[3].toInt())
                else -> null
            }
        } catch (e: Exception) {
            context.getString(R.string.ipp_no_link, host, port, e.message ?: context.getString(R.string.ipp_net_error))
        }
    }

    /** Cheap check from the settings screen: is this really «Некромант»? */
    fun probe(host: String, port: Int): Boolean = identity(host, port)

    /**
     * A Get-Printer-Attributes request whose reply names the printer. A real
     * capsule answers `printer-name=Necromant`; a random network printer (or a
     * print server that happens to listen on the same port) does not.
     */
    fun identity(host: String, port: Int): Boolean {
        if (host.isBlank()) return false
        // A raw printer port must never be poked with an IPP request: those
        // bytes are printed as garbage or park the printer in an error.
        if (port == 9100) return false
        return try {
            val conn = URL("http://$host:$port/ipp/print").openConnection() as HttpURLConnection
            conn.requestMethod = "POST"
            conn.doOutput = true
            conn.connectTimeout = 3000
            conn.readTimeout = 3000
            conn.setRequestProperty("Content-Type", "application/ipp")
            val body = ByteArrayOutputStream().apply {
                write(0x02); write(0x00)
                write(0x00); write(0x0B)          // Get-Printer-Attributes
                write(byteArrayOf(0, 0, 0, 1))
                write(0x01)
                write(text(0x47, "attributes-charset", "utf-8"))
                write(text(0x48, "attributes-natural-language", "ru"))
                write(0x03)
            }.toByteArray()
            conn.setFixedLengthStreamingMode(body.size)
            conn.outputStream.use { it.write(body) }
            val code = conn.responseCode
            val reply = conn.inputStream.use { it.readBytes() }
            conn.disconnect()
            code == 200 && String(reply, Charsets.ISO_8859_1).contains("Necromant")
        } catch (e: Exception) {
            false
        }
    }
}
