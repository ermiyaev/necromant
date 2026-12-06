package ru.necromant.print

import android.content.Context
import android.content.SharedPreferences

/** Everything the app remembers between runs. */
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

    /** «system», «ru» or «en»: the app language, independent of the phone. */
    fun lang(c: Context): String = p(c).getString("lang", "system") ?: "system"
    fun setLang(c: Context, lang: String) {
        p(c).edit().putString("lang", lang).apply()
    }

    /** «host» — через компьютер, «direct» — телефон сразу в принтер на роутере. */
    fun mode(c: Context): String = p(c).getString("mode", "host") ?: "host"
    fun setMode(c: Context, mode: String) {
        p(c).edit().putString("mode", mode).apply()
    }

    /** draft | text | photo */
    fun quality(c: Context): String = p(c).getString("quality", "photo") ?: "photo"
    fun setQuality(c: Context, quality: String) {
        p(c).edit().putString("quality", quality).apply()
    }

    /** The router with the printer in its USB port, for direct printing. */
    fun routerHost(c: Context): String = p(c).getString("router_host", "") ?: ""
    fun setRouterHost(c: Context, host: String) {
        p(c).edit().putString("router_host", host.trim()).apply()
    }

    fun lastResult(c: Context): String = p(c).getString("last_result", "") ?: ""
    fun setLastResult(c: Context, text: String) {
        p(c).edit().putString("last_result", text).apply()
    }

    /** Extra quarter-turns for a camera, so a phone that mounts it differently
     * can be put upright once and remembered. */
    fun cameraTurn(c: Context, id: String): Int = p(c).getInt("turn_$id", 0)
    fun setCameraTurn(c: Context, id: String, turn: Int) {
        p(c).edit().putInt("turn_$id", turn).apply()
    }

    /**
     * Percent of the print gamma: 100 is the scan as it is, 320 is what this
     * printer needed to put a pale pencil line on paper. Below 100 lightens.
     */
    fun contrast(c: Context): Int {
        val prefs = p(c)
        // The scale changed: 100 now means "as scanned" and the useful range is
        // 200-400, so a value saved on the old 40-200 scale is reset once.
        if (!prefs.getBoolean("contrast_v2", false)) {
            prefs.edit().putInt("contrast", 320).putBoolean("contrast_v2", true).apply()
        }
        return prefs.getInt("contrast", 320)
    }
    fun setContrast(c: Context, value: Int) {
        p(c).edit().putInt("contrast", value.coerceIn(40, 400)).apply()
    }
}
