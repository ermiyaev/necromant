package ru.necromant.print

import android.content.Context

/**
 * Печать всей очереди: по кабелю, если принтер на нём, иначе через роутер —
 * тем же движком, что и обычная печать.
 */
object QueuePrinter {

    /** Returns "" when everything went out, otherwise the reason. */
    fun printAll(
        context: Context,
        items: List<QueueStore.Item>,
        onProgress: (done: Int, total: Int, name: String) -> Unit,
    ): String {
        if (items.isEmpty()) return context.getString(R.string.source_empty)
        val mode = Prefs.mode(context)
        val device = UsbPrint.attached(context)
        val host = Prefs.routerHost(context)
        if (mode == "usb" && device == null) return context.getString(R.string.source_no_cable)
        if (mode != "usb" && device == null && host.isBlank()) {
            return context.getString(R.string.source_no_router)
        }
        val usb = if (device != null) {
            val (session, reason) = UsbPrint.open(context, device)
            if (session == null) return context.getString(R.string.source_cable_failed, reason)
            session
        } else {
            null
        }
        try {
            val quality = Prefs.quality(context)
            val contrast = Prefs.contrast(context)
            items.forEachIndexed { index, item ->
                onProgress(index + 1, items.size, item.name)
                val pdf = item.file.readBytes()
                val answer = CaptPrint.printPdf(
                    context,
                    pdf,
                    host,
                    null,
                    quality,
                    contrast,
                    usb,
                ) { _, _ -> }
                if (answer.isNotEmpty()) return "${item.name}: $answer"
            }
            return ""
        } finally {
            usb?.close()
        }
    }

    /** Название источника, по которому пойдёт печать сейчас. */
    fun source(context: Context): String {
        val device = UsbPrint.attached(context)
        if (device != null) return context.getString(R.string.source_cable, UsbPrint.describe(context, device))
        val host = Prefs.routerHost(context)
        return if (host.isBlank()) {
            context.getString(R.string.source_no_printer)
        } else {
            context.getString(R.string.source_router, host)
        }
    }
}
