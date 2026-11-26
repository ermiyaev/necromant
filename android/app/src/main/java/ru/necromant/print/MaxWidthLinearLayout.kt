package ru.necromant.print

import android.content.Context
import android.util.AttributeSet
import android.widget.LinearLayout

/**
 * The reading column of the app. On a phone it fills the screen; on a tablet
 * it stops at a comfortable width and is centred, instead of stretching cards
 * and lines across the whole panel.
 */
class MaxWidthLinearLayout @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
) : LinearLayout(context, attrs) {

    private val limit = (720f * resources.displayMetrics.density).toInt()

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val size = MeasureSpec.getSize(widthMeasureSpec)
        if (MeasureSpec.getMode(widthMeasureSpec) != MeasureSpec.UNSPECIFIED && size > limit) {
            // EXACTLY, not AT_MOST: a vertical LinearLayout with weighted rows
            // collapses to its longest word when the width is only a maximum.
            super.onMeasure(
                MeasureSpec.makeMeasureSpec(limit, MeasureSpec.EXACTLY),
                heightMeasureSpec,
            )
        } else {
            super.onMeasure(widthMeasureSpec, heightMeasureSpec)
        }
    }
}
