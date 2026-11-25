package ru.necromant.print

import java.io.ByteArrayOutputStream
import java.net.HttpURLConnection
import java.net.URL

/**
 * The same IPP request the desktop receiver answers: a Print-Job with one PDF.
 * No library is needed — the message is a few tagged attributes and the file.
 */
object Ipp {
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

    fun buildJob(host: String, port: Int, pdf: ByteArray, name: String): ByteArray {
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
        out.write(0x03)                           // end of attributes
        out.write(pdf)
        return out.toByteArray()
    }

    /** `null` when the page was accepted, otherwise a human-readable reason. */
    fun send(host: String, port: Int, pdf: ByteArray, name: String): String? {
        if (host.isBlank()) return "Не указан адрес компьютера с «Некромантом»."
        return try {
            val url = URL("http://$host:$port/ipp/print")
            val conn = url.openConnection() as HttpURLConnection
            conn.requestMethod = "POST"
            conn.doOutput = true
            conn.connectTimeout = 6000
            conn.readTimeout = 60000
            conn.setRequestProperty("Content-Type", "application/ipp")
            val body = buildJob(host, port, pdf, name)
            conn.setFixedLengthStreamingMode(body.size)
            conn.outputStream.use { it.write(body) }
            val code = conn.responseCode
            val reply = conn.inputStream.use { it.readBytes() }
            conn.disconnect()
            when {
                code != 200 -> "Компьютер ответил кодом $code."
                reply.size >= 4 && (reply[2].toInt() != 0 || reply[3].toInt() != 0) ->
                    "Принтер отказал: код ${reply[2].toInt()}/${reply[3].toInt()}."
                else -> null
            }
        } catch (e: Exception) {
            "Нет связи с $host:$port — ${e.message ?: "ошибка сети"}"
        }
    }

    /** Cheap check from the settings screen: does the receiver answer at all? */
    fun probe(host: String, port: Int): Boolean {
        if (host.isBlank()) return false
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
            conn.disconnect()
            code == 200
        } catch (e: Exception) {
            false
        }
    }
}
