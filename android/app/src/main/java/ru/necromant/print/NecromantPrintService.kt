package ru.necromant.print

import android.print.PageRange
import android.print.PrintAttributes
import android.print.PrinterCapabilitiesInfo
import android.print.PrinterId
import android.print.PrinterInfo
import android.printservice.PrintJob
import android.printservice.PrintService
import android.printservice.PrinterDiscoverySession
import java.io.FileInputStream
import java.net.URI

/**
 * The system-wide print service: it puts «Necromant» into every print dialog and
 * receives the finished PDF. The page is sent to the computer that runs the
 * capsule, which prints it on the LBP-810.
 *
 * The framework is strict about the order: a job must be started before its
 * document can be read and before it can be completed or failed. Skipping
 * `start()` makes the dialog sit for a while and then say «принтер не готов».
 */
class NecromantPrintService : PrintService() {
    /** Our own entry: the address is read from settings for every job. */
    private val ownId = "necromant://current/ipp/print"

    /** What the dialog currently knows, by printer id. */
    private val known = HashMap<String, PrinterInfo>()

    private var discovery: Discovery? = null

    override fun onCreatePrinterDiscoverySession(): PrinterDiscoverySession = Session()

    override fun onDisconnected() {
        discovery?.stop()
        discovery = null
        known.clear()
    }

    override fun onRequestCancelPrintJob(printJob: PrintJob) {
        runCatching { printJob.cancel() }
    }

    override fun onPrintJobQueued(printJob: PrintJob) {
        val info = printJob.info ?: return
        val name = info.label ?: "Документ"
        val target = target(info.printerId?.localId ?: "")
        val localId = info.printerId?.localId ?: ""
        val direct = Prefs.mode(this) == "direct" && !localId.startsWith("ipp://")
        val options = Ipp.Options(
            copies = info.copies.coerceAtLeast(1),
            pages = pages(info.pages),
            landscape = false,
            // The dialog is used for documents: halftone only adds dirt on fills.
            quality = "text",
        )

        // Every call into a PrintJob — start, document, progress, complete —
        // must happen on the main thread. A call from a worker thread kills the
        // whole process (IllegalAccessError), and the dialog then reports
        // «принтер не готов». Only reading the stream and the network run off
        // the main thread.
        if (!runCatching { printJob.start() }.getOrDefault(false)) return
        runCatching { printJob.setProgress(0.1f) }

        val parcel = runCatching { printJob.document?.data }.getOrNull()
        if (parcel == null) {
            runCatching { printJob.fail("в задании нет страницы") }
            return
        }

        Thread {
            var failure: String? = null
            try {
                // The descriptor belongs to the framework; read it without closing.
                val input = FileInputStream(parcel.fileDescriptor)
                val pdf = input.readBytes()
                ui { runCatching { printJob.setProgress(0.6f) } }
                if (pdf.isEmpty()) failure = "документ пуст"
                else if (direct) {
                    // Straight to the printer in the router's USB port: the
                    // same CAPT core the print screen uses, no computer.
                    val host = Prefs.routerHost(this)
                    if (host.isBlank()) {
                        failure = "Укажите адрес роутера с принтером в настройках."
                    } else {
                        val answer = CaptPrint.printPdf(this, pdf, host, options.pages, "text") { n, total ->
                            val progress = 0.1f + 0.8f * n / total.coerceAtLeast(1)
                            ui { runCatching { printJob.setProgress(progress) } }
                        }
                        failure = answer.ifEmpty { null }
                    }
                } else if (target.port == 9100) {
                    failure = "9100 — это порт принтера, а не компьютера. " +
                        "Для компьютера оставьте 6310."
                } else if (!Ipp.identity(target.host, target.port)) {
                    failure = "По адресу ${target.host}:${target.port} отвечает не «Некромант» — " +
                        "задание отменено, чтобы не попасть на чужой принтер."
                } else failure = Ipp.send(target.host, target.port, pdf, name, options)
            } catch (e: Exception) {
                failure = e.message ?: "ошибка печати"
            }
            val result = failure
            ui {
                // A cancelled job refuses to be completed or failed; that is fine.
                runCatching { if (result == null) printJob.complete() else printJob.fail(result) }
                Prefs.setLastResult(
                    this,
                    if (result == null) "Отправлено: $name" else "Не отправлено: $result",
                )
            }
        }.start()
    }

    private val main = android.os.Handler(android.os.Looper.getMainLooper())

    private fun ui(block: () -> Unit) {
        if (android.os.Looper.myLooper() == android.os.Looper.getMainLooper()) block()
        else main.post { runCatching(block) }
    }

    /** The framework numbers pages from zero; IPP wants one-based ranges. */
    private fun pages(ranges: Array<PageRange>?): List<IntRange> = ranges
        ?.filter { it.end != Int.MAX_VALUE && it.end >= it.start }
        ?.map { it.start + 1..it.end + 1 }
        ?: emptyList()

    private data class Addr(val host: String, val port: Int)

    /** Our own printer follows the settings; a discovered one carries its address. */
    private fun target(localId: String): Addr {
        if (!localId.startsWith("ipp://")) {
            val direct = Prefs.mode(this) == "direct"
            val host = if (direct) Prefs.routerHost(this) else Prefs.host(this)
            return Addr(host, if (direct) 9100 else Prefs.port(this))
        }
        val uri = runCatching { URI(localId) }.getOrNull()
        val host = uri?.host.orEmpty()
        if (host.isBlank()) return target("")
        return Addr(host, if ((uri?.port ?: -1) > 0) uri!!.port else Prefs.port(this))
    }

    private fun capabilities(id: PrinterId): PrinterCapabilitiesInfo =
        PrinterCapabilitiesInfo.Builder(id)
            .addMediaSize(PrintAttributes.MediaSize.ISO_A4, true)
            .addResolution(PrintAttributes.Resolution("600dpi", "600 dpi", 600, 600), true)
            .setColorModes(
                PrintAttributes.COLOR_MODE_MONOCHROME,
                PrintAttributes.COLOR_MODE_MONOCHROME,
            )
            .setDuplexModes(
                PrintAttributes.DUPLEX_MODE_NONE,
                PrintAttributes.DUPLEX_MODE_NONE,
            )
            .setMinMargins(PrintAttributes.Margins.NO_MARGINS)
            .build()

    private fun info(localId: String, label: String): PrinterInfo {
        val id = generatePrinterId(localId)
        return PrinterInfo.Builder(id, label, PrinterInfo.STATUS_IDLE)
            .setCapabilities(capabilities(id))
            .build()
    }

    private fun ownInfo(): PrinterInfo {
        val target = target("")
        val label = when {
            target.host.isBlank() -> "Necromant · укажите адрес в приложении"
            Prefs.mode(this) == "direct" -> "Necromant · роутер ${target.host}"
            else -> "Necromant · ${target.host}"
        }
        return info(ownId, label)
    }

    /** Printers shown in the dialog: our own entry and every answering capsule. */
    inner class Session : PrinterDiscoverySession() {
        override fun onStartPrinterDiscovery(priorityList: MutableList<PrinterId>) {
            known.clear()
            val own = ownInfo()
            known[own.id.localId] = own
            runCatching { addPrinters(listOf(own)) }
            // Direct mode has one printer: the one behind the router. A capsule
            // on some computer is not a target then.
            if (Prefs.mode(this@NecromantPrintService) == "direct") return

            val found = discovery ?: Discovery(this@NecromantPrintService).also { discovery = it }
            found.start { peer ->
                // The same machine already has the adjustable entry above.
                val current = target("")
                if (peer.host == current.host && peer.port == current.port) return@start
                val id = "ipp://${peer.host}:${peer.port}/ipp/print"
                val printer = info(id, "Necromant · ${peer.host}")
                known[id] = printer
                runCatching { addPrinters(listOf(printer)) }
            }
        }

        /**
         * The spooler asks whether printers are still there before a job is
         * created. Answering nothing makes it drop them and show «принтер не
         * готов», so every known printer is confirmed again.
         */
        override fun onValidatePrinters(printerIds: MutableList<PrinterId>) {
            val answer = ArrayList<PrinterInfo>()
            for (id in printerIds) {
                val printer = known[id.localId] ?: run {
                    // A printer from an earlier session: keep it if it has a real address.
                    val addr = target(id.localId)
                    if (addr.host.isBlank()) null else info(id.localId, "Necromant · ${addr.host}")
                }
                if (printer != null) {
                    known[id.localId] = printer
                    answer.add(printer)
                }
            }
            if (answer.isNotEmpty()) runCatching { addPrinters(answer) }
        }

        override fun onStartPrinterStateTracking(printerId: PrinterId) {
            known[printerId.localId]?.let { runCatching { addPrinters(listOf(it)) } }
        }

        override fun onStopPrinterStateTracking(printerId: PrinterId) {}

        override fun onStopPrinterDiscovery() {
            discovery?.stop()
            discovery = null
        }

        override fun onDestroy() {
            discovery?.stop()
            discovery = null
            known.clear()
        }
    }
}
