package ru.necromant.print

import android.content.Context
import android.content.res.Configuration
import java.util.Locale

/**
 * The language chosen in settings, independent of the phone.
 *
 * «system» leaves Android to decide from values-en / values, everything else
 * wraps the base context so every getString() in this activity already answers
 * in that language — no restart of the process, only of the screen.
 */
object Lang {
    fun wrap(base: Context): Context {
        val mode = Prefs.lang(base)
        if (mode == "system") {
            Locale.setDefault(base.resources.configuration.locales[0])
            return base
        }
        val locale = Locale(if (mode == "en") "en" else "ru")
        Locale.setDefault(locale)
        val config = Configuration(base.resources.configuration)
        config.setLocale(locale)
        return base.createConfigurationContext(config)
    }
}
