package ru.necromant.print

/** The Rust printing core, shared with the desktop capsule. */
object Core {
    init {
        System.loadLibrary("necro")
    }

    external fun nativeHello(): String
}
