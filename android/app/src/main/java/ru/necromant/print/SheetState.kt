package ru.necromant.print

import android.graphics.Bitmap

/**
 * What one sheet looks like before it is printed: the picture, the way the
 * sheet lies, how far the picture is scaled and where it sits. Shared by the
 * small preview and the full-screen one, and used again when the page is
 * drawn into the PDF.
 */
class SheetState {
    var bitmap: Bitmap? = null
    var landscape = false
    /** 1 = the picture fits the sheet; 2 = twice as large. */
    var scale = 1f
    /** Shift from the centre, as a fraction of the sheet side. */
    var dx = 0f
    var dy = 0f
    /** 0, 90, 180 or 270 degrees clockwise. */
    var rotation = 0
    /** Colour by default; the Ч/Б button shows how the printer will see it. */
    var gray = false
    /** 100 is the scan itself; the print contrast the person chose. */
    var contrast = 100
    var changed: (() -> Unit)? = null

    fun touch() {
        changed?.invoke()
    }

    fun reset() {
        scale = 1f
        dx = 0f
        dy = 0f
        rotation = 0
        touch()
    }
}
