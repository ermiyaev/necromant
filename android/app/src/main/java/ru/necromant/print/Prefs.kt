package ru.necromant.print

import android.content.Context
import android.content.SharedPreferences

/** Where the host computer is and how the window looks. */
object Prefs {
    private const val FILE = "necromant"
    private fun p(c: Context): SharedPreferences = c.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun host(c: Context): String = p(c).getString("host", "") ?: ""
    fun port(c: Context): Int = p(c).getInt("port", 6310)

    fun setHost(c: Context, host: String) {
        p(c).edit().putString("host", host.trim()).apply()
    }

    fun setPort(c: Context, port: Int) {
        p(c).edit().putInt("port", port).apply()
    }

    /** 0 — как в системе, 1 — тёмная, 2 — светлая. */
    fun theme(c: Context): Int = p(c).getInt("theme", 0)

    fun setTheme(c: Context, mode: Int) {
        p(c).edit().putInt("theme", mode).apply()
    }
}
