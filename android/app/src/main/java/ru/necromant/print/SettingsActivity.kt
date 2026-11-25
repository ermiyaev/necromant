package ru.necromant.print

import android.app.Activity
import android.content.res.Configuration
import android.os.Bundle
import android.widget.Button
import android.widget.EditText
import android.widget.RadioGroup
import android.widget.TextView
import android.widget.Toast

/** Everything that is chosen once: the mode, the computer, the theme. */
class SettingsActivity : Activity() {
    private var discovery: Discovery? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_settings)

        findViewById<Button>(R.id.back).setOnClickListener { finish() }

        val host = findViewById<EditText>(R.id.host)
        val port = findViewById<EditText>(R.id.port)
        val foundList = findViewById<TextView>(R.id.foundList)
        host.setText(Prefs.host(this))
        port.setText(Prefs.port(this).toString())

        val scheme = findViewById<ModeSchemeView>(R.id.scheme)
        val modeGroup = findViewById<RadioGroup>(R.id.modeGroup)
        val direct = Prefs.mode(this) == "direct"
        modeGroup.check(if (direct) R.id.modeDirect else R.id.modeHost)
        scheme.direct = direct
        modeGroup.setOnCheckedChangeListener { _, id ->
            val isDirect = id == R.id.modeDirect
            Prefs.setMode(this, if (isDirect) "direct" else "host")
            scheme.direct = isDirect
        }

        findViewById<Button>(R.id.save).setOnClickListener {
            Prefs.setHost(this, host.text.toString())
            Prefs.setPort(this, port.text.toString().toIntOrNull() ?: 6310)
            toast(getString(R.string.ok))
        }

        findViewById<Button>(R.id.check).setOnClickListener {
            val h = host.text.toString().trim()
            val p = port.text.toString().toIntOrNull() ?: 6310
            Thread {
                val ok = Ipp.probe(h, p)
                runOnUiThread { toast(getString(if (ok) R.string.ok else R.string.fail)) }
            }.start()
        }

        findViewById<Button>(R.id.scan).setOnClickListener {
            foundList.text = "…"
            val d = Discovery(this)
            discovery?.stop()
            discovery = d
            val lines = mutableListOf<String>()
            d.start { peer ->
                runOnUiThread {
                    lines.add("${peer.name} · ${peer.host}:${peer.port}")
                    foundList.text = lines.joinToString("\n")
                    host.setText(peer.host)
                    port.setText(peer.port.toString())
                    Prefs.setHost(this, peer.host)
                    Prefs.setPort(this, peer.port)
                }
            }
        }

        val themeGroup = findViewById<RadioGroup>(R.id.themeGroup)
        when (Prefs.theme(this)) {
            1 -> themeGroup.check(R.id.themeDark)
            2 -> themeGroup.check(R.id.themeLight)
            else -> themeGroup.check(R.id.themeSystem)
        }
        themeGroup.setOnCheckedChangeListener { _, id ->
            Prefs.setTheme(
                this,
                when (id) {
                    R.id.themeDark -> 1
                    R.id.themeLight -> 2
                    else -> 0
                },
            )
            recreate()
        }
    }

    override fun onDestroy() {
        discovery?.stop()
        discovery = null
        super.onDestroy()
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

    private fun toast(text: String) {
        Toast.makeText(this, text, Toast.LENGTH_SHORT).show()
    }
}
