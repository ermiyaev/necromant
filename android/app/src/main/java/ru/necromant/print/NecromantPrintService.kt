package ru.necromant.print

import android.os.ParcelFileDescriptor
import android.print.PrinterId
import android.print.PrinterInfo
import android.printservice.PrintJob
import android.printservice.PrintService
import android.printservice.PrinterDiscoverySession
import java.io.FileInputStream

/**
 * The system-wide print service: it puts «Necromant» into every print dialog and
 * receives the finished PDF. The page is sent to the computer that runs the
 * capsule, which prints it on the LBP-810.
 */
class NecromantPrintService : PrintService() {
    private var discovery: Discovery? = null

    override fun onCreatePrinterDiscoverySession(): PrinterDiscoverySession = Session()

    override fun onDisconnected() {
        discovery?.stop()
        discovery = null
    }

    override fun onRequestCancelPrintJob(printJob: PrintJob) {
        printJob.cancel()
    }

    override fun onPrintJobQueued(printJob: PrintJob) {
        val pdf = try {
            readPdf(printJob)
        } catch (e: Exception) {
            printJob.fail("Документ не читается: ${e.message}")
            return
        }
        val name = printJob.info?.label ?: "Документ"
        Thread {
            val error = Ipp.send(Prefs.host(this), Prefs.port(this), pdf, name)
            if (error == null) printJob.complete() else printJob.fail(error)
        }.start()
    }

    private fun readPdf(job: PrintJob): ByteArray {
        val pfd: ParcelFileDescriptor = job.document?.data
            ?: throw IllegalStateException("в задании нет страницы")
        FileInputStream(pfd.fileDescriptor).use { input -> return input.readBytes() }
    }

    /** Printers shown in the dialog: whichever copies of the capsule answer. */
    inner class Session : PrinterDiscoverySession() {
        override fun onStartPrinterDiscovery(priorityList: MutableList<PrinterId>) {
            // Always show at least one entry, even before anything is found: a
            // service with no printers is hidden from the dialog, and then the
            // person cannot even choose it to see why.
            val saved = Prefs.host(this@NecromantPrintService)
            val name = if (saved.isBlank()) {
                "Necromant · укажите адрес в приложении"
            } else {
                "Necromant · $saved"
            }
            val own = generatePrinterId("ipp://${saved.ifBlank { "указать" }}/ipp/print")
            addPrinters(
                listOf(
                    PrinterInfo.Builder(own, name, PrinterInfo.STATUS_IDLE).build()
                )
            )

            val found = discovery ?: Discovery(this@NecromantPrintService).also { discovery = it }
            found.start { peer ->
                val id = generatePrinterId("ipp://${peer.host}:${peer.port}/ipp/print")
                val info = PrinterInfo.Builder(id, "Necromant · ${peer.host}", PrinterInfo.STATUS_IDLE)
                    .build()
                addPrinters(listOf(info))
            }
        }

        override fun onStopPrinterDiscovery() {
            discovery?.stop()
            discovery = null
        }

        override fun onValidatePrinters(printerIds: MutableList<PrinterId>) {}

        override fun onStartPrinterStateTracking(printerId: PrinterId) {}

        override fun onStopPrinterStateTracking(printerId: PrinterId) {}

        override fun onDestroy() {
            discovery?.stop()
            discovery = null
        }
    }
}
