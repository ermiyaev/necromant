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
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast

/**
 * Очередь печати: карточки с предпросмотром, выбор долгим нажатием и большая
 * кнопка печати — в том же оформлении, что и допечатный просмотр.
 */
class QueueActivity : Activity() {

    private lateinit var list: LinearLayout
    private lateinit var status: TextView
    private lateinit var progress: TextView
    private lateinit var printButton: TextView
    private lateinit var selectionBar: LinearLayout
    private lateinit var selectionText: TextView
    private val selected = linkedSetOf<String>()
    private var busy = false
    private var items: List<QueueStore.Item> = emptyList()

    override fun attachBaseContext(newBase: android.content.Context) {
        super.attachBaseContext(Lang.wrap(newBase))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(if (night()) Color.BLACK else Color.WHITE)
        }
        root.addView(header())
        root.addView(body(), LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        selectionBar = selectionBar()
        root.addView(selectionBar)
        root.addView(bottomBar())
        setContentView(root)
        refresh()
    }

    override fun onResume() {
        super.onResume()
        refresh()
    }

    // ---- look and feel -----------------------------------------------------

    private fun applyTheme() {
        val dark = when (Prefs.theme(this)) {
            1 -> true
            2 -> false
            else -> night()
        }
        setTheme(if (dark) R.style.AppTheme_Dark else R.style.AppTheme)
    }

    private fun night(): Boolean =
        (resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK) ==
            android.content.res.Configuration.UI_MODE_NIGHT_YES

    private fun accent(): Int = attr(R.attr.accent, Color.GRAY)

    private fun muted(): Int = attr(R.attr.muted, Color.GRAY)

    private fun text(): Int = if (night()) Color.WHITE else Color.BLACK

    private fun attr(id: Int, fallback: Int): Int {
        val value = TypedValue()
        return if (theme.resolveAttribute(id, value, true) && value.type != TypedValue.TYPE_NULL) {
            if (value.type >= TypedValue.TYPE_FIRST_COLOR_INT && value.type <= TypedValue.TYPE_LAST_COLOR_INT) {
                value.data
            } else {
                try {
                    resources.getColorStateList(value.resourceId, theme).defaultColor
                } catch (e: Exception) {
                    fallback
                }
            }
        } else {
            fallback
        }
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    // ---- pieces ------------------------------------------------------------

    private fun header(): View = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(12), dp(10), dp(10), dp(4))
        addView(
            ImageView(this@QueueActivity).apply {
                setImageResource(R.drawable.ic_chevron_left)
                setColorFilter(accent())
                setPadding(dp(10), dp(10), dp(10), dp(10))
                setOnClickListener { finish() }
            },
            LinearLayout.LayoutParams(dp(44), dp(44)),
        )
        addView(
            TextView(this@QueueActivity).apply {
                text = getString(R.string.queue_title)
                textSize = 22f
                setTextColor(text())
                setPadding(dp(4), 0, 0, 0)
            },
            LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f),
        )
        addView(
            ImageView(this@QueueActivity).apply {
                setImageResource(R.drawable.ic_trash)
                setColorFilter(muted())
                setPadding(dp(10), dp(10), dp(10), dp(10))
                contentDescription = getString(R.string.queue_clear)
                setOnClickListener { confirmClear() }
            },
            LinearLayout.LayoutParams(dp(44), dp(44)),
        )
    }

    private fun body(): View {
        val scroll = ScrollView(this)
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), 0, dp(16), dp(8))
        }
        status = TextView(this).apply {
            textSize = 12.5f
            setTextColor(muted())
            setPadding(0, 0, 0, dp(6))
        }
        column.addView(status)
        progress = TextView(this).apply {
            textSize = 12f
            setTextColor(muted())
            setPadding(0, 0, 0, dp(6))
        }
        column.addView(progress)
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        column.addView(list)
        scroll.addView(column)
        return scroll
    }

    private fun selectionBar(): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(16), dp(4), dp(16), dp(4))
        visibility = View.GONE
        selectionText = TextView(this@QueueActivity).apply {
            textSize = 13f
            setTextColor(text())
        }
        addView(selectionText, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        addView(textButton(getString(R.string.queue_delete)) { deleteSelected() })
        addView(textButton(getString(R.string.queue_pdf)) { mergeSelected() })
        addView(textButton(getString(R.string.queue_cancel)) { clearSelection() })
    }

    private fun textButton(label: String, action: () -> Unit): TextView =
        TextView(this).apply {
            text = label
            textSize = 13f
            setTextColor(accent())
            setPadding(dp(10), dp(8), dp(10), dp(8))
            isClickable = true
            setOnClickListener { if (!busy) action() }
        }

    private fun bottomBar(): View = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(16), dp(6), dp(16), dp(12))
        addView(iconPill(R.drawable.ic_file_plus, getString(R.string.queue_add)) { pick() })
        printButton = accentPill(getString(R.string.print_now)) { printQueue() }
        addView(
            printButton,
            LinearLayout.LayoutParams(0, dp(60), 1f).apply {
                marginStart = dp(8)
                marginEnd = dp(8)
            },
        )
        addView(iconPill(R.drawable.ic_save_pdf, getString(R.string.queue_pdf)) { mergeAll() })
    }

    private fun iconPill(icon: Int, label: String, action: () -> Unit): View =
        LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setBackgroundResource(R.drawable.pill_outline)
            isClickable = true
            isFocusable = true
            setOnClickListener { if (!busy) action() }
            addView(
                ImageView(this@QueueActivity).apply {
                    setImageResource(icon)
                    setColorFilter(accent())
                    importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
                },
                LinearLayout.LayoutParams(dp(22), dp(22)),
            )
            addView(
                TextView(this@QueueActivity).apply {
                    text = label
                    textSize = 9.5f
                    setTextColor(accent())
                    gravity = Gravity.CENTER
                    isSingleLine = true
                    setPadding(0, dp(3), 0, 0)
                },
            )
        }.also { it.layoutParams = LinearLayout.LayoutParams(dp(72), dp(60)) }

    private fun accentPill(label: String, action: () -> Unit): TextView =
        TextView(this).apply {
            text = label
            gravity = Gravity.CENTER
            textSize = 15f
            setTextColor(attr(R.attr.onAccent, Color.WHITE))
            setBackgroundResource(R.drawable.pill_accent)
            isClickable = true
            isFocusable = true
            setOnClickListener { if (!busy) action() }
        }

    // ---- data --------------------------------------------------------------

    private fun refresh() {
        items = QueueStore.items(this)
        selected.retainAll(items.map { it.id }.toSet())
        status.text = getString(R.string.queue_source, QueuePrinter.source(this))
        list.removeAllViews()
        if (items.isEmpty()) {
            selectionBar.visibility = View.GONE
            list.addView(
                TextView(this).apply {
                    text = getString(R.string.queue_empty)
                    textSize = 13f
                    setTextColor(muted())
                    setPadding(0, dp(12), 0, 0)
                },
            )
            return
        }
        items.forEach { item ->
            list.addView(
                row(item),
                LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ).apply { bottomMargin = dp(8) },
            )
        }
        updateSelectionBar()
    }

    private fun row(item: QueueStore.Item): View = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setBackgroundResource(R.drawable.card)
        setPadding(dp(10), dp(10), dp(8), dp(10))
        if (item.id in selected) setBackgroundColor(attr(R.attr.accentSoft, Color.LTGRAY))
        addView(
            ImageView(this@QueueActivity).apply {
                val preview = thumbnail(item)
                if (preview != null) {
                    setImageBitmap(preview)
                    scaleType = ImageView.ScaleType.FIT_CENTER
                } else {
                    setImageResource(R.drawable.ic_file)
                    setColorFilter(muted())
                    setPadding(dp(10), dp(10), dp(10), dp(10))
                }
            },
            LinearLayout.LayoutParams(dp(60), dp(84)),
        )
        addView(
            LinearLayout(this@QueueActivity).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(dp(12), 0, dp(8), 0)
                addView(
                    TextView(this@QueueActivity).apply {
                        text = item.name
                        textSize = 14.5f
                        setTextColor(text())
                        maxLines = 3
                    },
                )
                addView(
                    TextView(this@QueueActivity).apply {
                        text = getString(R.string.queue_pages_short, item.pages)
                        textSize = 12f
                        setTextColor(muted())
                        setPadding(0, dp(3), 0, 0)
                    },
                )
            },
            LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f),
        )
        addView(
            ImageView(this@QueueActivity).apply {
                setImageResource(R.drawable.ic_minus)
                setColorFilter(muted())
                setPadding(dp(10), dp(10), dp(10), dp(10))
                setOnClickListener { if (!selecting()) removeOne(item) }
            },
            LinearLayout.LayoutParams(dp(44), dp(44)),
        )
        setOnClickListener {
            if (selecting()) toggle(item) else open(item)
        }
        setOnLongClickListener {
            toggle(item)
            true
        }
    }

    /** Full screen: pages, swipes and «в допечатную подготовку» for this file. */
    private fun open(item: QueueStore.Item) {
        startActivity(
            Intent(this, QueueViewerActivity::class.java)
                .putExtra("file", item.file.absolutePath)
                .putExtra("queue_id", item.id)
                .putExtra("name", item.name),
        )
    }

    private fun thumbnail(item: QueueStore.Item): Bitmap? = try {
        ParcelFileDescriptor.open(item.file, ParcelFileDescriptor.MODE_READ_ONLY).use { pfd ->
            PdfRenderer(pfd).use { renderer ->
                if (renderer.pageCount == 0) {
                    null
                } else {
                    renderer.openPage(0).use { page ->
                        val width = dp(60)
                        val height = (page.height * (width.toFloat() / page.width)).toInt()
                        val bitmap = Bitmap.createBitmap(width, height.coerceAtLeast(1), Bitmap.Config.ARGB_8888)
                        bitmap.eraseColor(Color.WHITE)
                        page.render(bitmap, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                        bitmap
                    }
                }
            }
        }
    } catch (e: Exception) {
        null
    }

    // ---- selection ---------------------------------------------------------

    private fun selecting(): Boolean = selected.isNotEmpty()

    private fun toggle(item: QueueStore.Item) {
        if (!selected.remove(item.id)) selected.add(item.id)
        refresh()
    }

    private fun clearSelection() {
        selected.clear()
        refresh()
    }

    private fun updateSelectionBar() {
        selectionBar.visibility = if (selecting()) View.VISIBLE else View.GONE
        selectionText.text = getString(R.string.queue_selected, selected.size)
    }

    private fun selectedItems(): List<QueueStore.Item> = items.filter { it.id in selected }

    private fun removeOne(item: QueueStore.Item) {
        android.app.AlertDialog.Builder(this)
            .setMessage(getString(R.string.queue_remove_one, item.name))
            .setPositiveButton(R.string.queue_delete) { _, _ ->
                QueueStore.remove(item)
                refresh()
            }
            .setNegativeButton(R.string.queue_cancel, null)
            .show()
    }

    private fun deleteSelected() {
        val list = selectedItems()
        if (list.isEmpty()) return
        android.app.AlertDialog.Builder(this)
            .setMessage(getString(R.string.queue_remove_many, list.size))
            .setPositiveButton(R.string.queue_delete) { _, _ ->
                list.forEach { QueueStore.remove(it) }
                selected.clear()
                refresh()
            }
            .setNegativeButton(R.string.queue_cancel, null)
            .show()
    }

    private fun confirmClear() {
        if (items.isEmpty()) {
            toast(getString(R.string.queue_is_empty))
            return
        }
        android.app.AlertDialog.Builder(this)
            .setTitle(R.string.queue_clear)
            .setMessage(getString(R.string.queue_clear_confirm, items.size))
            .setPositiveButton(R.string.queue_delete) { _, _ ->
                QueueStore.clear(this)
                selected.clear()
                refresh()
            }
            .setNegativeButton(R.string.queue_cancel, null)
            .show()
    }

    // ---- actions -----------------------------------------------------------

    private fun pick() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*"
            putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("application/pdf", "image/*"))
            putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        }
        @Suppress("DEPRECATION")
        startActivityForResult(intent, PICK)
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != PICK || resultCode != RESULT_OK) return
        val uris = mutableListOf<Uri>()
        data?.clipData?.let { clip ->
            for (i in 0 until clip.itemCount) uris.add(clip.getItemAt(i).uri)
        }
        data?.data?.let { uris.add(it) }
        var added = 0
        uris.forEach { uri ->
            val name = uri.lastPathSegment?.substringAfterLast('/') ?: getString(R.string.file_default)
            if (QueueStore.add(this, uri, name) != null) added++
        }
        toast(if (added > 0) getString(R.string.queue_added, added) else getString(R.string.queue_add_failed))
        refresh()
    }

    private fun printQueue() {
        if (items.isEmpty()) {
            toast(getString(R.string.queue_is_empty))
            return
        }
        busy = true
        printButton.text = getString(R.string.print_working)
        printButton.alpha = 0.7f
        Thread {
            val failure = QueuePrinter.printAll(this, items) { done, total, name ->
                runOnUiThread { progress.text = getString(R.string.queue_printing, done, total, name) }
            }
            runOnUiThread {
                busy = false
                printButton.text = getString(R.string.print_now)
                printButton.alpha = 1f
                progress.text = if (failure.isEmpty()) getString(R.string.queue_printed, items.size) else failure
                if (failure.isEmpty()) {
                    toast(getString(R.string.queue_printed_all))
                    QueueStore.clear(this)
                    refresh()
                } else {
                    showFailure(failure)
                }
            }
        }.start()
    }

    private fun showFailure(text: String) {
        android.app.AlertDialog.Builder(this)
            .setTitle(R.string.print_failed_title)
            .setMessage(text)
            .setPositiveButton(android.R.string.ok, null)
            .show()
    }

    private fun mergeAll() = saveMerged(items, getString(R.string.queue_pdf_name))

    private fun mergeSelected() {
        val chosen = selectedItems()
        if (chosen.isEmpty()) return
        saveMerged(chosen, getString(R.string.queue_selected_pdf))
        clearSelection()
    }

    private fun saveMerged(chosen: List<QueueStore.Item>, fileName: String) {
        val file = QueueStore.merge(this, chosen)
        if (file == null) {
            toast(getString(R.string.queue_pdf_failed))
            return
        }
        val target = java.io.File(getExternalFilesDir(null) ?: filesDir, fileName)
        file.copyTo(target, overwrite = true)
        progress.text = getString(
            R.string.queue_single,
            target.absolutePath,
            chosen.sumOf { it.pages },
        )
        toast(getString(R.string.queue_pdf_saved))
    }

    private fun toast(text: String) {
        Toast.makeText(this, text, Toast.LENGTH_LONG).show()
    }

    private companion object {
        const val PICK = 7
    }
}
