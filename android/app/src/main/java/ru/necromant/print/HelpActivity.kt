package ru.necromant.print

import android.app.Activity
import android.content.Intent
import android.content.res.Configuration
import android.net.Uri
import android.os.Bundle
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import android.widget.Toast

/**
 * The long version of «Как это работает»: two routes, what a router must have,
 * and a live check of the router's print server.
 */
class HelpActivity : Activity() {
    override fun attachBaseContext(newBase: android.content.Context) {
        super.attachBaseContext(Lang.wrap(newBase))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_help)

        findViewById<TextView>(R.id.back).setOnClickListener { finish() }

        link(
            R.id.linkOpenWrt,
            "https://openwrt.org/docs/guide-user/services/print_server/p910nd.server",
        )
        link(R.id.linkTelegram, "https://t.me/stmatrixx")
        link(R.id.linkGithub, "https://github.com/ermiyaev/necromant")
        link(R.id.linkMail, "mailto:eugene.ermiyaev@gmail.com")
        link(
            R.id.linkKeenetic,
            "https://support.keenetic.com/hero/kn-1011/en/45722-printing-from-mobile-devices-to-a-usb-printer-over-wi-fi.html",
        )
        link(
            R.id.linkAsus,
            "https://www.asus.com/ru/support/faq/114024",
        )
        link(
            R.id.linkPadavan,
            "https://github.com/andy-padavan/rt-n56u",
        )

        val router = findViewById<EditText>(R.id.routerHost)
        val result = findViewById<TextView>(R.id.checkResult)
        router.setText(Prefs.routerHost(this))

        findViewById<Button>(R.id.checkRouter).setOnClickListener {
            val host = router.text.toString().trim()
            if (host.isBlank()) {
                show(result, R.string.check_no_link, false)
                return@setOnClickListener
            }
            Prefs.setRouterHost(this, host)
            show(result, R.string.check_running, null)
            Thread {
                val verdict = RouterCheck.run(host)
                runOnUiThread {
                    val text = when (verdict) {
                        RouterCheck.Result.READY -> R.string.check_ok
                        RouterCheck.Result.ONE_WAY -> R.string.check_one_way
                        RouterCheck.Result.CLOSED -> R.string.check_closed
                        RouterCheck.Result.NO_LINK -> R.string.check_no_link
                    }
                    show(result, text, verdict == RouterCheck.Result.READY)
                }
            }.start()
        }
    }

    private fun show(view: TextView, text: Int, good: Boolean?) {
        view.setText(text)
        view.setTextColor(themeColor(if (good == true) R.attr.accent else R.attr.muted))
    }

    private fun link(id: Int, url: String) {
        findViewById<TextView>(id).setOnClickListener {
            try {
                startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
            } catch (e: Exception) {
                Toast.makeText(this, R.string.help_no_browser, Toast.LENGTH_SHORT).show()
            }
        }
    }

    /** A colour from the current theme, so a forced dark theme works too. */
    private fun themeColor(attr: Int): Int {
        val values = obtainStyledAttributes(intArrayOf(attr))
        return try {
            values.getColor(0, 0xFF000000.toInt())
        } finally {
            values.recycle()
        }
    }

    private fun applyTheme() {
        val dark = when (Prefs.theme(this)) {
            1 -> true
            2 -> false
            else -> (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
                Configuration.UI_MODE_NIGHT_YES
        }
        setTheme(if (dark) R.style.AppTheme_Dark else R.style.AppTheme)
    }
}
