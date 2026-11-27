package ru.necromant.print

/** The Rust printing core, shared with the desktop capsule. */
object Core {
    init {
        System.loadLibrary("necro")
    }

    external fun nativeHello(): String

    /** True when a CAPT printer answers through the router. */
    external fun nativePresent(host: String, port: Int): Boolean

    /** Model, firmware and block size, or "" when the printer stays silent. */
    external fun nativeInfo(host: String, port: Int): String

    /**
     * Sheet corners in picture fractions, clockwise from the top-left:
     * `x0,y0,…,x3,y3`, or an empty array when no sheet is found.
     */
    external fun nativeDetectCorners(width: Int, height: Int, gray: ByteArray): FloatArray

    /**
     * Send one page at 600 dpi: [gray] is the printable window row by row,
     * 0 = black, 255 = white. Returns "" when the sheet went out, otherwise
     * a message for the person.
     */
    external fun nativePrint(
        host: String,
        port: Int,
        gray: ByteArray,
        width: Int,
        height: Int,
        quality: String,
    ): String

    /** One line per model: `name|protocol|ready` or `name|protocol|planned`. */
    external fun nativeModels(): String
}
