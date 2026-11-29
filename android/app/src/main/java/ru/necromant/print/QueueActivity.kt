package ru.necromant.print

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.net.Uri
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast

/**
 * Очередь печати: подготовить задания заранее, напечатать всё, когда принтер
 * рядом, и сложить в один PDF.
 */
class QueueActivity : Activity() {

    private lateinit var list: LinearLayout
    private lateinit var status: TextView
    private lateinit var progress: TextView
    private var busy = false

    override fun onCreate(savedInstanceState: Bundle?) {
        applyTheme()
        super.onCreate(savedInstanceState)
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(18), dp(18), dp(18), dp(14))
            setBackgroundColor(if (dark()) Color.BLACK else Color.WHITE)
        }
        root.addView(
            TextView(this).apply {
                text = "Очередь печати"
                textSize = 24f
                setTextColor(if (dark()) Color.WHITE else Color.BLACK)
            },
        )
        status = TextView(this).apply {
            textSize = 12.5f
            setPadding(0, dp(4), 0, dp(8))
        }
        root.addView(status)
        progress = TextView(this).apply {
            textSize = 12f
            setPadding(0, 0, 0, dp(6))
        }
        root.addView(progress)

        val scroll = ScrollView(this)
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        scroll.addView(list)
        root.addView(scroll, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))

        root.addView(
            row(
                button("Добавить файл") { pick() },
                button("В один PDF") { merge() },
            ),
        )
        root.addView(
            button("НАПЕЧАТАТЬ ОЧЕРЕДЬ") { printQueue() }.apply {
                setPadding(0, dp(14), 0, dp(4))
            },
        )
        root.addView(button("Назад") { finish() })
        setContentView(root)
        refresh()
    }

    override fun onResume() {
        super.onResume()
        refresh()
    }

    private fun dark(): Boolean =
        (resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK) ==
            android.content.res.Configuration.UI_MODE_NIGHT_YES

    private fun applyTheme() {
        val dark = when (Prefs.theme(this)) {
            1 -> true
            2 -> false
            else -> dark()
        }
        setTheme(if (dark) R.style.AppTheme_Dark else R.style.AppTheme)
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    private fun row(vararg views: View): LinearLayout =
        LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            views.forEach { addView(it, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)) }
        }

    private fun button(text: String, action: () -> Unit): Button =
        Button(this).apply {
            this.text = text
            setOnClickListener { if (!busy) action() }
        }

    private fun refresh() {
        status.text = "Источник: ${QueuePrinter.source(this)}"
        list.removeAllViews()
        val items = QueueStore.items(this)
        if (items.isEmpty()) {
            list.addView(
                TextView(this).apply {
                    text = "Пусто. Добавьте PDF или фотографии — они будут ждать принтера."
                    textSize = 13f
                    setPadding(0, dp(10), 0, 0)
                },
            )
            return
        }
        items.forEach { item ->
            val line = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(8), 0, dp(8))
            }
            line.addView(
                TextView(this).apply {
                    text = "${item.name}\nстр. ${item.pages}"
                    textSize = 14f
                    setTypeface(typeface, Typeface.NORMAL)
                },
                LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f),
            )
            line.addView(
                button("Убрать") {
                    QueueStore.remove(item)
                    refresh()
                }.apply {
                    textSize = 12f
                },
            )
            list.addView(line)
        }
    }

    private fun pick() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*"
            putExtra(
                Intent.EXTRA_MIME_TYPES,
                arrayOf("application/pdf", "image/*"),
            )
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
            val name = uri.lastPathSegment?.substringAfterLast('/') ?: "файл"
            if (QueueStore.add(this, uri, name) != null) added++
        }
        toast(if (added > 0) "Добавлено: $added" else "Не удалось добавить")
        refresh()
    }

    private fun printQueue() {
        val items = QueueStore.items(this)
        if (items.isEmpty()) {
            toast("Очередь пуста")
            return
        }
        busy = true
        Thread {
            val failure = QueuePrinter.printAll(this, items) { done, total, name ->
                runOnUiThread { progress.text = "Печатаю $done из $total: $name…" }
            }
            runOnUiThread {
                busy = false
                progress.text = if (failure.isEmpty()) "Напечатано: ${items.size}" else failure
                if (failure.isEmpty()) {
                    toast("Очередь напечатана")
                    QueueStore.clear(this)
                    refresh()
                }
            }
        }.start()
    }

    private fun merge() {
        val items = QueueStore.items(this)
        val file = QueueStore.merge(this, items)
        if (file == null) {
            toast("Не удалось собрать PDF")
            return
        }
        val target = java.io.File(
            getExternalFilesDir(null) ?: filesDir,
            "очередь.pdf",
        )
        file.copyTo(target, overwrite = true)
        toast("PDF: ${target.absolutePath}")
        progress.text = "Один файл: ${target.name} · ${items.sumOf { it.pages }} стр."
    }

    private fun toast(text: String) {
        Toast.makeText(this, text, Toast.LENGTH_LONG).show()
    }

    private companion object {
        const val PICK = 7
    }
}
