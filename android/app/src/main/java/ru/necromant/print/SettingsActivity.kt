package ru.necromant.print

import android.app.Activity
import android.content.Intent
import android.app.AlertDialog
import android.content.res.Configuration
import android.os.Bundle
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.RadioGroup
import android.widget.TextView
import android.widget.Toast

/** Everything that is chosen once: the mode, the computer, the theme. */
class SettingsActivity : Activity() {
    private var discovery: Discovery? = null

    override fun attachBaseContext(newBase: android.content.Context) {
        super.attachBaseContext(Lang.wrap(newBase))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_settings)

        findViewById<Button>(R.id.back).setOnClickListener { finish() }

        // Contrast and its test sheet live here too: a person who wants to
        // check the printer should not have to walk through the scanner.
        val contrastBar = findViewById<android.widget.SeekBar>(R.id.settingsContrast)
        val contrastValue = findViewById<TextView>(R.id.settingsContrastValue)
        contrastBar.progress = Prefs.contrast(this) - 40
        contrastValue.text = "${Prefs.contrast(this)}%"
        contrastBar.setOnSeekBarChangeListener(object : android.widget.SeekBar.OnSeekBarChangeListener {
            override fun onProgressChanged(bar: android.widget.SeekBar?, progress: Int, fromUser: Boolean) {
                val value = 40 + progress
                contrastValue.text = "$value%"
                if (fromUser) Prefs.setContrast(this@SettingsActivity, value)
            }

            override fun onStartTrackingTouch(bar: android.widget.SeekBar?) = Unit
            override fun onStopTrackingTouch(bar: android.widget.SeekBar?) = Unit
        })
        findViewById<Button>(R.id.testContrast).setOnClickListener { askContrast() }

        val coreInfo = findViewById<TextView>(R.id.coreInfo)
        coreInfo.text = try {
            val rows = Core.nativeModels()
                .lines()
                .filter { it.isNotBlank() }
                .map { it.split('|') }
            val ready = rows.filter { it.getOrNull(2) == "ready" }.map { it[0] }
            val untested = rows
                .filter { it.getOrNull(1) == "SCoA" && it.getOrNull(2) != "ready" }
                .map { it[0] }
            val hiscoa = rows.filter { it.getOrNull(1) == "Hi-SCoA" }.map { it[0] }
            buildString {
                append(getString(R.string.diag_core, Core.nativeHello()))
                if (ready.isNotEmpty()) {
                    append("\n").append(getString(R.string.diag_ready, ready.joinToString(", ")))
                }
                if (untested.isNotEmpty()) {
                    append("\n").append(getString(R.string.diag_untested, untested.joinToString(", ")))
                }
                if (hiscoa.isNotEmpty()) {
                    append("\n").append(getString(R.string.diag_hiscoa, hiscoa.joinToString(", ")))
                }
            }
        } catch (e: Throwable) {
            getString(R.string.diag_core_failed, e.message ?: "")
        }

        val host = findViewById<EditText>(R.id.host)
        val port = findViewById<EditText>(R.id.port)
        val foundList = findViewById<LinearLayout>(R.id.foundList)
        host.setText(Prefs.host(this))
        port.setText(Prefs.port(this).toString())

        val schemeHost = findViewById<ModeSchemeView>(R.id.schemeHost)
        val schemeDirect = findViewById<ModeSchemeView>(R.id.schemeDirect)
        schemeHost.direct = false
        schemeDirect.direct = true

        // Кабель OTG: показываем, что принтер найден и разрешён ли доступ.
        val usbStatus = findViewById<TextView>(R.id.usbStatus)
        fun showUsb() {
            val device = UsbPrint.attached(this)
            usbStatus.text = when {
                device == null -> getString(R.string.usb_not_connected)
                UsbPrint.hasPermission(this, device) ->
                    getString(R.string.usb_found_allowed, UsbPrint.describe(this, device))
                else ->
                    getString(R.string.usb_found_need, UsbPrint.describe(this, device))
            }
        }
        showUsb()
        findViewById<Button>(R.id.usbAllow).setOnClickListener {
            val device = UsbPrint.attached(this)
            if (device == null) {
                toast(getString(R.string.usb_none))
                return@setOnClickListener
            }
            Thread {
                val (session, reason) = UsbPrint.open(this, device)
                runOnUiThread {
                    session?.close()
                    showUsb()
                    toast(
                        if (session != null) getString(R.string.access_granted)
                        else getString(R.string.access_failed, reason),
                    )
                }
            }.start()
        }

        val computerCard = findViewById<View>(R.id.computerCard)
        val routerCard = findViewById<View>(R.id.routerCard)
        val routerEdit = findViewById<EditText>(R.id.routerHostSettings)
        val routerResult = findViewById<TextView>(R.id.routerResult)
        routerEdit.setText(Prefs.routerHost(this))

        val schemeUsb = findViewById<ModeSchemeView>(R.id.schemeUsb)
        schemeUsb.direct = false
        schemeUsb.usb = true
        val usbCard = findViewById<View>(R.id.usbCard)

        fun showMode(mode: String) {
            schemeHost.active = mode == "host"
            schemeDirect.active = mode == "direct"
            schemeUsb.active = mode == "usb"
            computerCard.visibility = if (mode == "host") View.VISIBLE else View.GONE
            routerCard.visibility = if (mode == "direct") View.VISIBLE else View.GONE
            usbCard.visibility = if (mode == "usb") View.VISIBLE else View.GONE
        }

        val modeGroup = findViewById<RadioGroup>(R.id.modeGroup)
        val mode = Prefs.mode(this)
        modeGroup.check(
            when (mode) {
                "direct" -> R.id.modeDirect
                "usb" -> R.id.modeUsb
                else -> R.id.modeHost
            },
        )
        showMode(mode)
        modeGroup.setOnCheckedChangeListener { _, id ->
            val chosen = when (id) {
                R.id.modeDirect -> "direct"
                R.id.modeUsb -> "usb"
                else -> "host"
            }
            val isDirect = chosen == "direct"
            val isUsb = chosen == "usb"
            Prefs.setMode(this, chosen)
            showMode(chosen)
            if (isUsb) {
                showUsb()
            }
            if (isDirect) {
                AlertDialog.Builder(this)
                    .setTitle(R.string.router_limits_title)
                    .setMessage(R.string.router_limits)
                    .setPositiveButton(android.R.string.ok) { _, _ ->
                        routerEdit.requestFocus()
                    }
                    .show()
            }
        }

        fun checkRouter() {
            val host = routerEdit.text.toString().trim()
            if (host.isBlank()) {
                routerResult.setText(R.string.check_no_link)
                return
            }
            Prefs.setRouterHost(this, host)
            routerResult.setText(R.string.check_running)
            Thread {
                val verdict = RouterCheck.run(host)
                val details = if (verdict == RouterCheck.Result.READY) {
                    Core.nativeInfo(host, 9100)
                } else {
                    ""
                }
                runOnUiThread {
                    val base = getString(
                        when (verdict) {
                            RouterCheck.Result.READY -> R.string.check_ok
                            RouterCheck.Result.ONE_WAY -> R.string.check_one_way
                            RouterCheck.Result.CLOSED -> R.string.check_closed
                            RouterCheck.Result.NO_LINK -> R.string.check_no_link
                        },
                    )
                    routerResult.text = if (details.isNotEmpty()) "$base\n$details" else base
                }
            }.start()
        }

        findViewById<Button>(R.id.routerCheckSettings).setOnClickListener { checkRouter() }

        val routerFound = findViewById<LinearLayout>(R.id.routerFoundList)
        findViewById<Button>(R.id.routerScan).setOnClickListener {
            routerFound.removeAllViews()
            routerResult.setText(getString(R.string.scanning_net))
            LanScan.start(
                onFound = { found, name ->
                    runOnUiThread {
                        val row = TextView(this).apply {
                            val where = if (name != null) "$name\n$found:9100" else "$found:9100"
                            text = getString(R.string.found_printer, where)
                            textSize = 13f
                            setTextColor(0xFF57D08D.toInt())
                            setPadding(0, dp(8), 0, dp(8))
                            isClickable = true
                            setOnClickListener {
                                routerEdit.setText(found)
                                checkRouter()
                            }
                        }
                        routerFound.addView(row)
                    }
                },
                onDone = {
                    runOnUiThread {
                        routerResult.setText(
                            if (routerFound.childCount == 0) {
                                getString(R.string.no_printers)
                            } else {
                                getString(R.string.choose_printer)
                            },
                        )
                    }
                },
            )
        }

        findViewById<Button>(R.id.testPage).setOnClickListener { sendTestPage() }

        findViewById<Button>(R.id.save).setOnClickListener {
            val chosenPort = port.text.toString().toIntOrNull() ?: 6310
            if (chosenPort == 9100) {
                toast(getString(R.string.port_9100))
                return@setOnClickListener
            }
            Prefs.setHost(this, host.text.toString())
            Prefs.setPort(this, chosenPort)
            toast(getString(R.string.ok))
        }

        findViewById<Button>(R.id.check).setOnClickListener {
            val h = host.text.toString().trim()
            val p = port.text.toString().toIntOrNull() ?: 6310
            if (p == 9100) {
                toast(getString(R.string.port_9100))
                return@setOnClickListener
            }
            Thread {
                val ok = Ipp.probe(h, p)
                runOnUiThread { toast(getString(if (ok) R.string.ok else R.string.fail)) }
            }.start()
        }

        findViewById<Button>(R.id.scan).setOnClickListener {
            foundList.removeAllViews()
            val d = Discovery(this)
            discovery?.stop()
            discovery = d
            d.start { peer ->
                runOnUiThread {
                    val row = TextView(this).apply {
                        val state = if (peer.printer) getString(R.string.with_printer) else getString(R.string.without_printer)
                        text = getString(R.string.peer_line, peer.name, peer.host, peer.port, state)
                        textSize = 13f
                        setTextColor(if (peer.printer) 0xFF57D08D.toInt() else 0xFFC8B26A.toInt())
                        setPadding(0, dp(8), 0, dp(8))
                        isClickable = true
                        setOnClickListener {
                            host.setText(peer.host)
                            port.setText(peer.port.toString())
                            Prefs.setHost(this@SettingsActivity, peer.host)
                            Prefs.setPort(this@SettingsActivity, peer.port)
                            toast(getString(R.string.ok))
                        }
                    }
                    foundList.addView(row)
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

        // The app language, independent of the phone: the screen is rebuilt
        // with the chosen locale, everything else keeps working.
        val langGroup = findViewById<RadioGroup>(R.id.langGroup)
        when (Prefs.lang(this)) {
            "ru" -> langGroup.check(R.id.langRu)
            "en" -> langGroup.check(R.id.langEn)
            else -> langGroup.check(R.id.langSystem)
        }
        langGroup.setOnCheckedChangeListener { _, id ->
            Prefs.setLang(
                this,
                when (id) {
                    R.id.langRu -> "ru"
                    R.id.langEn -> "en"
                    else -> "system"
                },
            )
            // Every screen above this one was built with the old language, and
            // recreate() would only rebuild settings. Starting the root again
            // with a cleared task gives all of them the new locale at once.
            startActivity(
                Intent(this, MainActivity::class.java).addFlags(
                    Intent.FLAG_ACTIVITY_CLEAR_TOP or
                        Intent.FLAG_ACTIVITY_NEW_TASK or
                        Intent.FLAG_ACTIVITY_CLEAR_TASK,
                ),
            )
            finish()
        }
    }

    /** The same calibration story as in the print screen. */
    private fun askContrast() {
        android.app.AlertDialog.Builder(this)
            .setTitle(R.string.contrast_calibration_title)
            .setMessage(R.string.contrast_calibration_text)
            .setPositiveButton(R.string.contrast_calibration_send) { _, _ ->
                if (Prefs.mode(this) != "direct") {
                    Toast.makeText(this, R.string.print_test_direct, Toast.LENGTH_LONG).show()
                    return@setPositiveButton
                }
                val host = Prefs.routerHost(this)
                if (host.isBlank()) {
                    Toast.makeText(this, R.string.print_test_no_router, Toast.LENGTH_LONG).show()
                    return@setPositiveButton
                }
                ContrastTest.start(
                    this,
                    host,
                    R.string.print_test_preparing,
                    R.string.print_test_sent,
                    R.string.print_test_failed,
                )
            }
            .setNegativeButton(R.string.cancel, null)
            .show()
    }

    override fun onDestroy() {
        discovery?.stop()
        discovery = null
        super.onDestroy()
    }

    /** One page, sent straight to the computer: the shortest end-to-end check. */
    private fun sendTestPage() {
        val host = Prefs.host(this)
        if (host.isBlank()) {
            toast(getString(R.string.need_host))
            return
        }
        val document = android.graphics.pdf.PdfDocument()
        val page = document.startPage(
            android.graphics.pdf.PdfDocument.PageInfo.Builder(595, 842, 1).create(),
        )
        val paint = android.graphics.Paint().apply { isAntiAlias = true; textSize = 26f }
        page.canvas.drawText("Necromant", 60f, 110f, paint)
        paint.textSize = 15f
        page.canvas.drawText(getString(R.string.test_line1), 60f, 150f, paint)
        page.canvas.drawText(getString(R.string.test_line2), 60f, 180f, paint)
        document.finishPage(page)
        val out = java.io.ByteArrayOutputStream()
        document.writeTo(out)
        document.close()
        val pdf = out.toByteArray()
        toast(getString(R.string.test_sending))
        Thread {
            val answer = Ipp.send(this, host, Prefs.port(this), pdf, getString(R.string.test_title)) ?: getString(R.string.sent)
            Prefs.setLastResult(this, answer)
            runOnUiThread { toast(answer) }
        }.start()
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

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()
}
