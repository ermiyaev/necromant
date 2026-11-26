package ru.necromant.print

import android.app.Activity
import android.content.Intent
import android.content.res.Configuration
import android.graphics.ImageDecoder
import android.graphics.drawable.AnimatedImageDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.print.PrintManager
import android.provider.Settings
import android.widget.Button
import android.widget.ImageView
import android.widget.RadioGroup
import android.widget.TextView
import android.widget.Toast

/**
 * The first screen: whether printing is ready, two ways to choose what to print
 * and the quality of the next sheet. Everything that is set once lives in the
 * settings screen.
 */
class MainActivity : Activity() {
    private val openFile = 42
    private val openPhoto = 43
    /** Ten quick pokes on the printer light the skull; a slow one does not. */
    private var heroTaps = 0
    private var heroTapAt = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        findViewById<ImageView>(R.id.wordmark).setImageResource(
            if (darkTheme()) R.drawable.wordmark_dark else R.drawable.wordmark_light,
        )

        val serviceBanner = findViewById<android.view.View>(R.id.serviceBanner)
        serviceBanner.visibility = if (printServiceEnabled()) android.view.View.GONE else android.view.View.VISIBLE

        findViewById<Button>(R.id.enableService).setOnClickListener {
            startActivity(Intent(Settings.ACTION_PRINT_SETTINGS))
        }

        findViewById<TextView>(R.id.openSettings).setOnClickListener {
            startActivity(Intent(this, SettingsActivity::class.java))
        }

        findViewById<TextView>(R.id.openHelp).setOnClickListener {
            startActivity(Intent(this, HelpActivity::class.java))
        }

        findViewById<android.view.View>(R.id.pickCollage).setOnClickListener {
            startActivity(Intent(this, CollageActivity::class.java))
        }

        tapPrinterForSkull()

        val quality = findViewById<RadioGroup>(R.id.qualityGroup)
        when (Prefs.quality(this)) {
            "draft" -> quality.check(R.id.qualityDraft)
            "text" -> quality.check(R.id.qualityText)
            else -> quality.check(R.id.qualityPhoto)
        }
        quality.setOnCheckedChangeListener { _, id ->
            Prefs.setQuality(
                this,
                when (id) {
                    R.id.qualityDraft -> "draft"
                    R.id.qualityText -> "text"
                    else -> "photo"
                },
            )
        }

        findViewById<android.view.View>(R.id.pickFile).setOnClickListener {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "*/*"
                putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
                putExtra(
                    Intent.EXTRA_MIME_TYPES,
                    arrayOf(
                        "application/pdf",
                        "image/*",
                        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                        "application/msword",
                        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                        "application/vnd.ms-excel",
                        "application/vnd.oasis.opendocument.spreadsheet",
                        "application/rtf",
                        "text/rtf",
                        "text/csv",
                        "text/tab-separated-values",
                        "text/plain",
                        "text/markdown",
                        "text/html",
                    ),
                )
            }
            startActivityForResult(intent, openFile)
        }

        // Two ways in, because people think "document" and "picture" separately:
        // one opens the file manager, the other the gallery.
        findViewById<android.view.View>(R.id.pickPhoto).setOnClickListener {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "image/*"
                putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
            }
            startActivityForResult(intent, openPhoto)
        }

        showLast()
        handleShared(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleShared(intent)
    }

    /** Only true when our service is among the ones the system has enabled. */
    private fun printServiceEnabled(): Boolean {
        val manager = getSystemService(PrintManager::class.java) ?: return false
        return manager.isPrintServiceEnabled(
            android.content.ComponentName(this, NecromantPrintService::class.java),
        )
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (resultCode != RESULT_OK) return
        if (requestCode != openFile && requestCode != openPhoto) return
        val picked = mutableListOf<Uri>()
        val clip = data?.clipData
        if (clip != null) {
            for (index in 0 until clip.itemCount) {
                picked.add(clip.getItemAt(index).uri)
            }
        }
        data?.data?.let { if (picked.isEmpty()) picked.add(it) }
        openPrint(picked)
    }

    /**
     * «Поделиться → Necromant»: one picture or a whole selection. The print
     * screen opens first, so the pages can be set up before they are sent.
     */
    private fun handleShared(intent: Intent?) {
        when (intent?.action) {
            Intent.ACTION_VIEW -> {
                val uri = intent.data ?: return
                openPrint(listOf(uri))
            }
            Intent.ACTION_SEND -> {
                val uri = intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM) ?: return
                openPrint(listOf(uri))
            }
            Intent.ACTION_SEND_MULTIPLE -> {
                val list = intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM) ?: return
                openPrint(list)
            }
        }
    }

    private fun openPrint(uris: List<Uri>) {
        if (uris.isEmpty()) return
        val screen = Intent(this, PrintActivity::class.java).apply {
            putParcelableArrayListExtra("uris", ArrayList(uris))
            data = uris.first()
            putExtra("mime", contentResolver.getType(uris.first()) ?: "")
        }
        startActivity(screen)
    }

    /**
     * Ten quick pokes on the printer light the skull and it burns on its own.
     * A pause longer than half a second starts the count again, so an ordinary
     * poke at the picture never sets it off by accident.
     */
    private fun tapPrinterForSkull() {
        val hero = findViewById<ImageView>(R.id.hero)
        hero.setOnClickListener {
            val now = SystemClock.elapsedRealtime()
            if (now - heroTapAt > 650) heroTaps = 0
            heroTapAt = now
            heroTaps++
            if (heroTaps < 10) return@setOnClickListener
            heroTaps = 0
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                try {
                    val source = ImageDecoder.createSource(resources, R.raw.skull)
                    val drawable = ImageDecoder.decodeDrawable(source)
                    hero.setImageDrawable(drawable)
                    (drawable as? AnimatedImageDrawable)?.start()
                    return@setOnClickListener
                } catch (e: Exception) {
                    // Fall through to the still first frame.
                }
            }
            hero.setImageResource(R.raw.skull)
        }
    }

    override fun onResume() {
        super.onResume()
        val banner = findViewById<android.view.View>(R.id.serviceBanner)
        banner.visibility = if (printServiceEnabled()) android.view.View.GONE else android.view.View.VISIBLE
        showLast()
    }

    /** The «last print» card stays out of the way until something was printed. */
    private fun showLast() {
        val text = Prefs.lastResult(this)
        findViewById<TextView>(R.id.lastResult).text = text
        findViewById<android.view.View>(R.id.lastCard).visibility =
            if (text.isBlank()) android.view.View.GONE else android.view.View.VISIBLE
    }

    private fun applyTheme() {
        setTheme(if (darkTheme()) R.style.AppTheme_Dark else R.style.AppTheme)
    }

    private fun darkTheme(): Boolean = when (Prefs.theme(this)) {
        1 -> true
        2 -> false
        else -> (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
            Configuration.UI_MODE_NIGHT_YES
    }

    private fun toast(text: String) {
        Toast.makeText(this, text, Toast.LENGTH_SHORT).show()
    }
}
