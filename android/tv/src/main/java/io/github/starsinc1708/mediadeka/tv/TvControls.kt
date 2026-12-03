package io.github.starsinc1708.mediadeka.tv

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.InsetDrawable
import android.graphics.drawable.LayerDrawable
import android.graphics.drawable.StateListDrawable
import android.view.Gravity
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import io.github.starsinc1708.mediadeka.CANVAS
import io.github.starsinc1708.mediadeka.DISABLED_INK
import io.github.starsinc1708.mediadeka.INK
import io.github.starsinc1708.mediadeka.MUTED
import io.github.starsinc1708.mediadeka.PORCELAIN
import io.github.starsinc1708.mediadeka.PORCELAIN_INK
import io.github.starsinc1708.mediadeka.RULE
import io.github.starsinc1708.mediadeka.SURFACE
import kotlin.math.roundToInt

internal enum class TvSurface(val rest: Int, val focused: Int, val pressed: Int, val disabled: Int) {
    Ghost(Color.TRANSPARENT, SURFACE, RULE, Color.TRANSPARENT),
    Secondary(SURFACE, SURFACE, RULE, SURFACE),
    Porcelain(PORCELAIN, PORCELAIN, 0xffdedbe0.toInt(), SURFACE),
}

internal fun Context.tvDp(value: Int): Int = (value * resources.displayMetrics.density).roundToInt()

internal fun Context.tvColumn() = LinearLayout(this).apply {
    orientation = LinearLayout.VERTICAL
}

internal fun Context.tvRow() = LinearLayout(this).apply {
    orientation = LinearLayout.HORIZONTAL
    gravity = Gravity.CENTER_VERTICAL
}

internal fun Context.tvTypeface(bold: Boolean = false): Typeface = Typeface.create(
    resources.getFont(R.font.golos_text),
    if (bold) Typeface.BOLD else Typeface.NORMAL,
)

internal fun Context.tvText(size: Float, color: Int = INK, bold: Boolean = false) =
    TextView(this).apply {
        textSize = size
        setTextColor(color)
        typeface = tvTypeface(bold)
    }

internal fun Context.tvShape(fill: Int, radius: Int, edge: Int = 0, stroke: Int = 1) =
    GradientDrawable().apply {
        setColor(fill)
        cornerRadius = tvDp(radius).toFloat()
        if (edge != 0) setStroke(tvDp(stroke), edge)
    }

internal fun Context.tvBackdrop() = GradientDrawable(
    GradientDrawable.Orientation.TL_BR,
    intArrayOf(CANVAS, CANVAS, SURFACE),
)

internal fun Context.tvInputBackground(): Drawable = StateListDrawable().apply {
    fun face(edge: Int, stroke: Int) = GradientDrawable(
        GradientDrawable.Orientation.TOP_BOTTOM,
        intArrayOf(CANVAS, SURFACE),
    ).apply {
        cornerRadius = tvDp(14).toFloat()
        setStroke(tvDp(stroke), edge)
    }
    addState(intArrayOf(-android.R.attr.state_enabled), face(RULE, 1))
    addState(intArrayOf(android.R.attr.state_focused), face(INK, 2))
    addState(intArrayOf(), face(RULE, 1))
}

private fun Context.tvControlBackground(role: TvSurface, radius: Int) = StateListDrawable().apply {
    fun face(fill: Int, focused: Boolean): Drawable {
        if (role != TvSurface.Porcelain) {
            return tvShape(fill, radius, if (focused) INK else Color.TRANSPARENT, 2)
        }
        return LayerDrawable(arrayOf(
            tvShape(Color.TRANSPARENT, radius, if (focused) INK else Color.TRANSPARENT, 2),
            InsetDrawable(tvShape(fill, radius - 4), tvDp(4)),
        ))
    }
    addState(intArrayOf(-android.R.attr.state_enabled), face(role.disabled, false))
    addState(intArrayOf(android.R.attr.state_focused, android.R.attr.state_pressed), face(role.pressed, true))
    addState(intArrayOf(android.R.attr.state_focused), face(role.focused, true))
    addState(intArrayOf(android.R.attr.state_pressed), face(role.pressed, false))
    addState(intArrayOf(), face(role.rest, false))
}

internal fun Context.tvButton(
    label: CharSequence,
    role: TvSurface = TvSurface.Ghost,
    radius: Int = 12,
    action: () -> Unit,
) = Button(this).apply {
    text = label
    typeface = tvTypeface(true)
    textSize = 17f
    isAllCaps = false
    gravity = Gravity.CENTER
    includeFontPadding = false
    isFocusable = true
    minHeight = tvDp(52)
    minimumHeight = tvDp(52)
    setPadding(tvDp(14), tvDp(4), tvDp(14), tvDp(4))
    backgroundTintList = null
    stateListAnimator = null
    background = tvControlBackground(role, radius)
    val color = when (role) {
        TvSurface.Ghost -> MUTED
        TvSurface.Secondary -> INK
        TvSurface.Porcelain -> PORCELAIN_INK
    }
    setTextColor(ColorStateList(
        arrayOf(intArrayOf(-android.R.attr.state_enabled), intArrayOf(android.R.attr.state_focused), intArrayOf()),
        intArrayOf(DISABLED_INK, if (role == TvSurface.Ghost) INK else color, color),
    ))
    setOnClickListener { action() }
}
