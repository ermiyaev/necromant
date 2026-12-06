package ru.necromant.print

import android.app.Activity
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.pdf.PdfRenderer
import android.net.Uri
import android.os.Bundle
import android.os.ParcelFileDescriptor
import android.util.TypedValue
import android.view.GestureDetector
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView

/**
 * Полноэкранный просмотр одного файла из очереди: листание стрелками и свайпом,
 * счётчик страниц и кнопка «в допечатную подготовку» только для него.
 */
class QueueViewerActivity : Activity() {

    private lateinit var pageView: ImageView
    private lateinit var counter: TextView
    private lateinit var file: java.io.File
    private lateinit var queueId: String
    private lateinit var name: String
    private var renderer: PdfRenderer? = null
    private var descriptor: ParcelFileDescriptor? = null
    private var page = 0
    private var count = 0
    private lateinit var gestures: GestureDetector
    private lateinit var stage: LinearLayout

    override fun attachBaseContext(newBase: android.content.Context) {
        super.attachBaseContext(Lang.wrap(newBase))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        val path = intent.getStringExtra("file") ?: run { finish(); return }
        queueId = intent.getStringExtra("queue_id") ?: ""
        file = java.io.File(path)
        name = intent.getStringExtra("name") ?: file.nameWithoutExtension
        if (!file.isFile) {
            finish()
            return
        }
        descriptor = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
        renderer = PdfRenderer(descriptor!!)
        count = renderer?.pageCount ?: 0

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.BLACK)
        }
        root.addView(topBar())
        val stage = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
        }
        this.stage = stage
        stage.addView(arrow(R.drawable.ic_chevron_left) { show(page - 1) })
        pageView = ImageView(this).apply {
            // The white sheet is exactly the page: its own proportions, not the
            // whole screen. Anything else looks like a stretched sheet.
            scaleType = ImageView.ScaleType.FIT_CENTER
            setBackgroundColor(Color.WHITE)
        }
        stage.addView(pageView)
        stage.addView(arrow(R.drawable.ic_chevron_right) { show(page + 1) })
        root.addView(stage, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        root.addView(bottomBar())
        setContentView(root)

        gestures = GestureDetector(this, object : GestureDetector.SimpleOnGestureListener() {
            override fun onFling(
                e1: MotionEvent?,
                e2: MotionEvent,
                velocityX: Float,
                velocityY: Float,
            ): Boolean {
                if (e1 == null) return false
                val dx = e2.x - e1.x
                if (kotlin.math.abs(dx) < 60) return false
                if (dx < 0) show(page + 1) else show(page - 1)
                return true
            }
        })
        stage.setOnTouchListener { _, event ->
            gestures.onTouchEvent(event)
            true
        }
        show(0)
    }

    override fun onDestroy() {
        try {
            renderer?.close()
            descriptor?.close()
        } catch (e: Exception) {
        }
        super.onDestroy()
    }

    private fun applyTheme() {
        val dark = when (Prefs.theme(this)) {
            1 -> true
            2 -> false
            else -> (resources.configuration.uiMode and
                android.content.res.Configuration.UI_MODE_NIGHT_MASK) ==
                android.content.res.Configuration.UI_MODE_NIGHT_YES
        }
        setTheme(if (dark) R.style.AppTheme_Dark else R.style.AppTheme)
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    private fun accent(): Int {
        val value = TypedValue()
        return if (theme.resolveAttribute(R.attr.accent, value, true)) value.data else Color.GRAY
    }

    private fun topBar(): View = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(10), dp(10), dp(12), dp(2))
        addView(
            ImageView(this@QueueViewerActivity).apply {
                setImageResource(R.drawable.ic_chevron_left)
                setColorFilter(accent())
                setPadding(dp(10), dp(10), dp(10), dp(10))
                setOnClickListener { finish() }
            },
            LinearLayout.LayoutParams(dp(44), dp(44)),
        )
        addView(
            TextView(this@QueueViewerActivity).apply {
                text = name
                textSize = 15f
                setTextColor(Color.WHITE)
                maxLines = 1
            },
            LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f),
        )
    }

    private fun arrow(icon: Int, action: () -> Unit): View =
        ImageView(this).apply {
            setImageResource(icon)
            setColorFilter(accent())
            setPadding(dp(8), dp(8), dp(8), dp(8))
            setOnClickListener { action() }
            layoutParams = LinearLayout.LayoutParams(dp(40), dp(40))
        }

    private fun bottomBar(): View = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(16), dp(6), dp(16), dp(14))
        counter = TextView(this@QueueViewerActivity).apply {
            textSize = 13f
            setTextColor(Color.LTGRAY)
        }
        addView(counter)
        addView(
            TextView(this@QueueViewerActivity).apply {
                text = getString(R.string.viewer_print)
                gravity = Gravity.CENTER
                textSize = 15f
                setTextColor(Color.WHITE)
                setBackgroundResource(R.drawable.pill_accent)
                isClickable = true
                setOnClickListener { toPrintPreview() }
            },
            LinearLayout.LayoutParams(0, dp(52), 1f).apply { marginStart = dp(12) },
        )
    }

    private fun show(index: Int) {
        if (count == 0) return
        page = index.coerceIn(0, count - 1)
        counter.text = getString(R.string.qv_page, page + 1, count)
        // The stage may not be measured on the first call: wait for it, then
        // fit the page into the space that is actually there.
        if (stage.width == 0 || stage.height == 0) {
            stage.post { show(page) }
            return
        }
        val bitmap = render(page)
        if (bitmap != null) {
            pageView.setImageBitmap(bitmap)
            pageView.layoutParams = LinearLayout.LayoutParams(bitmap.width, bitmap.height)
            pageView.invalidate()
        }
    }

    /** Fit the page into the stage, keeping the page's own proportions. */
    private fun render(index: Int): Bitmap? {
        val availableWidth = (stage.width - dp(96)).coerceAtLeast(dp(120))
        val availableHeight = (stage.height - dp(8)).coerceAtLeast(dp(120))
        return try {
            renderer?.openPage(index)?.use { p ->
                val scale = minOf(
                    availableWidth.toFloat() / p.width,
                    availableHeight.toFloat() / p.height,
                )
                val width = (p.width * scale).toInt().coerceAtLeast(1)
                val height = (p.height * scale).toInt().coerceAtLeast(1)
                val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
                bitmap.eraseColor(Color.WHITE)
                p.render(bitmap, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                bitmap
            }
        } catch (e: Exception) {
            null
        }
    }

    /** Только этот документ — в допечатную подготовку, с пометкой для очереди. */
    private fun toPrintPreview() {
        val intent = Intent(this, PrintActivity::class.java).apply {
            putExtra("uris", arrayListOf(Uri.fromFile(file)))
            putExtra("queue_id", queueId)
        }
        startActivity(intent)
    }
}
