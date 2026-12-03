package io.github.starsinc1708.mediadeka

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.InsetDrawable
import android.graphics.drawable.LayerDrawable
import android.graphics.drawable.StateListDrawable
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import kotlin.math.roundToInt

internal val CANVAS = 0xff0e0d12.toInt()
internal val SURFACE = 0xff201e26.toInt()
internal val INK = 0xfff0edf4.toInt()
internal val MUTED = 0xffb5afbe.toInt()
internal val COPPER = 0xffffb778.toInt()
internal val RULE = 0xff3b3642.toInt()
internal val PORCELAIN = 0xfff0edf0.toInt()
internal val PORCELAIN_INK = 0xff17151b.toInt()
internal val DISABLED_INK = 0xff827c88.toInt()

private val ENABLED = android.R.attr.state_enabled
private val FOCUSED = android.R.attr.state_focused
private val HOVERED = android.R.attr.state_hovered
private val PRESSED = android.R.attr.state_pressed

internal fun Context.dp(value: Int): Int = (value * resources.displayMetrics.density).roundToInt()

internal fun Context.column() = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }

internal fun Context.row() = LinearLayout(this).apply {
    orientation = LinearLayout.HORIZONTAL
    gravity = Gravity.CENTER_VERTICAL
}

internal fun Context.text(size: Float, color: Int = INK, bold: Boolean = false) =
    TextView(this).apply {
        textSize = size
        setTextColor(color)
        typeface = Typeface.create(resources.getFont(R.font.golos_text), if (bold) Typeface.BOLD else Typeface.NORMAL)
    }

internal fun Context.action(label: Int, secondary: Boolean = false, handler: () -> Unit) = Button(this).apply {
    setText(label)
    setTextColor(controlTint(if (secondary) INK else MUTED, INK))
    textSize = 14f
    typeface = resources.getFont(R.font.golos_text)
    isAllCaps = false
    backgroundTintList = null
    stateListAnimator = null
    background = controlBackground(if (secondary) ControlSurface.Secondary else ControlSurface.Ghost, 12)
    minHeight = dp(48)
    setPadding(dp(12), dp(6), dp(12), dp(6))
    setOnClickListener { handler() }
}

internal fun Context.surface(color: Int, radius: Int, border: Int = 0) = GradientDrawable().apply {
    setColor(color)
    cornerRadius = dp(radius).toFloat()
    if (border != 0) setStroke(dp(1), border)
}

internal fun controlTint(rest: Int, interaction: Int = rest) = ColorStateList(
    arrayOf(intArrayOf(-ENABLED), intArrayOf(FOCUSED), intArrayOf(HOVERED), intArrayOf(PRESSED), intArrayOf()),
    intArrayOf(DISABLED_INK, interaction, interaction, interaction, rest),
)

internal fun Context.ghostBackground(radius: Int = 12): Drawable = controlBackground(ControlSurface.Ghost, radius)

internal fun Context.recessedInput(focused: Boolean) = GradientDrawable(
    GradientDrawable.Orientation.TOP_BOTTOM,
    intArrayOf(CANVAS, SURFACE),
).apply {
    cornerRadius = dp(14).toFloat()
    setStroke(dp(if (focused) 2 else 1), if (focused) INK else RULE)
}

private enum class ControlSurface(val rest: Int, val hover: Int, val press: Int, val disabled: Int) {
    Ghost(Color.TRANSPARENT, 0x12f0edf4, 0x24f0edf4, Color.TRANSPARENT),
    Secondary(0xc7201e26.toInt(), 0xd937333e.toInt(), 0xe617151d.toInt(), 0xc7201e26.toInt()),
    Porcelain(PORCELAIN, 0xfffbf8fb.toInt(), 0xffdedbe0.toInt(), RULE),
}

private fun Context.controlBackground(role: ControlSurface, radius: Int) = StateListDrawable().apply {
    fun face(color: Int, focus: Boolean = false): Drawable {
        val border = if (focus) INK else Color.TRANSPARENT
        if (role != ControlSurface.Porcelain) return surface(color, radius, border)
        return LayerDrawable(arrayOf(
            surface(Color.TRANSPARENT, radius, border),
            InsetDrawable(surface(color, radius - 3), dp(3)),
        ))
    }

    addState(intArrayOf(-ENABLED), face(role.disabled))
    addState(intArrayOf(FOCUSED, PRESSED), face(role.press, focus = true))
    addState(intArrayOf(FOCUSED, HOVERED), face(role.hover, focus = true))
    addState(intArrayOf(FOCUSED), face(role.rest, focus = true))
    addState(intArrayOf(PRESSED), face(role.press))
    addState(intArrayOf(HOVERED), face(role.hover))
    addState(intArrayOf(), face(role.rest))
}

internal fun Context.backdrop() = LayerDrawable(arrayOf(
    GradientDrawable(GradientDrawable.Orientation.TL_BR, intArrayOf(0xff19171d.toInt(), CANVAS, 0xff1d1619.toInt())),
    GradientDrawable().apply {
        colors = intArrayOf(0x454e3128, 0x004e3128)
        gradientType = GradientDrawable.RADIAL_GRADIENT
        gradientRadius = dp(380).toFloat()
        setGradientCenter(0.98f, 0.72f)
    },
))

internal fun Context.iconButton(
    glyph: Glyph,
    description: Int,
    edge: Int = 48,
    filled: Boolean = false,
    action: () -> Unit,
) = ImageButton(this).apply {
    val inset = (edge - if (filled) 30 else 24) / 2
    backgroundTintList = null
    stateListAnimator = null
    val role = if (filled) ControlSurface.Porcelain else ControlSurface.Ghost
    background = controlBackground(role, edge / 2)
    setPadding(dp(inset), dp(inset), dp(inset), dp(inset))
    scaleType = ImageView.ScaleType.FIT_CENTER
    setControlGlyph(glyph, filled)
    contentDescription = context.getString(description)
    isFocusable = true
    minimumWidth = dp(48)
    minimumHeight = dp(48)
    setOnClickListener { action() }
}

internal fun View.show(enabled: Boolean) {
    visibility = if (enabled) View.VISIBLE else View.GONE
}

internal fun ImageView.setGlyph(glyph: Glyph, color: Int = INK) {
    setImageDrawable(GlyphDrawable(glyph, ColorStateList.valueOf(color), context.dp(24)))
}

internal fun ImageButton.setControlGlyph(glyph: Glyph, filled: Boolean) {
    val colors = if (filled) controlTint(PORCELAIN_INK) else controlTint(MUTED, INK)
    setImageDrawable(GlyphDrawable(glyph, colors, context.dp(24)))
}

internal fun Context.cover(radius: Int, iconSize: Int) = ImageView(this).apply {
    val shape = GradientDrawable(
        GradientDrawable.Orientation.TL_BR,
        intArrayOf(0xff40343c.toInt(), 0xff29242e.toInt(), 0xff302322.toInt()),
    ).apply {
        cornerRadius = dp(radius).toFloat()
        setStroke(dp(1), RULE)
    }
    val symbol = GlyphDrawable(Glyph.Note, ColorStateList.valueOf(0xffad8571.toInt()), dp(iconSize))
    background = LayerDrawable(arrayOf(shape, symbol)).apply {
        setLayerGravity(1, Gravity.CENTER)
        setLayerSize(1, dp(iconSize), dp(iconSize))
    }
    clipToOutline = true
    scaleType = ImageView.ScaleType.CENTER_CROP
    importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
}

internal enum class Glyph { Search, Library, Back, Down, Clear, More, Play, Pause, Previous, Next, Queue, Note, Active }

private class GlyphDrawable(
    private val glyph: Glyph,
    private val colors: ColorStateList,
    private val size: Int,
) : Drawable() {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = this@GlyphDrawable.colors.defaultColor
        strokeWidth = 1.8f
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }

    override fun isStateful() = colors.isStateful

    override fun onStateChange(state: IntArray): Boolean {
        val next = colors.getColorForState(state, colors.defaultColor)
        if (next == paint.color) return false
        paint.color = next
        invalidateSelf()
        return true
    }

    override fun draw(canvas: Canvas) {
        canvas.save()
        val edge = minOf(bounds.width(), bounds.height())
        canvas.translate(bounds.exactCenterX() - edge / 2f, bounds.exactCenterY() - edge / 2f)
        canvas.scale(edge / 24f, edge / 24f)
        paint.style = Paint.Style.STROKE
        when (glyph) {
            Glyph.Search -> {
                canvas.drawCircle(10.3f, 10.3f, 6.6f, paint)
                canvas.drawLine(15f, 15f, 20.5f, 20.5f, paint)
            }
            Glyph.Library -> {
                canvas.drawRoundRect(4f, 4f, 8f, 20f, 1f, 1f, paint)
                canvas.drawRoundRect(10f, 3f, 14f, 20f, 1f, 1f, paint)
                canvas.drawLine(17f, 5f, 20f, 19.5f, paint)
            }
            Glyph.Back -> canvas.drawPath(path(15f, 5f, 8f, 12f, 15f, 19f), paint)
            Glyph.Down -> canvas.drawPath(path(5f, 9f, 12f, 16f, 19f, 9f), paint)
            Glyph.Clear -> {
                canvas.drawLine(7f, 7f, 17f, 17f, paint)
                canvas.drawLine(17f, 7f, 7f, 17f, paint)
            }
            Glyph.More -> {
                paint.style = Paint.Style.FILL
                for (offset in 0..2) canvas.drawCircle(5f + offset * 7f, 12f, 1.4f, paint)
            }
            Glyph.Play -> {
                paint.style = Paint.Style.FILL_AND_STROKE
                canvas.drawPath(path(7f, 4.5f, 19.5f, 12f, 7f, 19.5f).apply { close() }, paint)
            }
            Glyph.Pause -> {
                paint.style = Paint.Style.FILL
                canvas.drawRoundRect(6f, 4f, 9.5f, 20f, 1f, 1f, paint)
                canvas.drawRoundRect(14.5f, 4f, 18f, 20f, 1f, 1f, paint)
            }
            Glyph.Previous, Glyph.Next -> {
                if (glyph == Glyph.Previous) {
                    canvas.translate(24f, 0f)
                    canvas.scale(-1f, 1f)
                }
                paint.style = Paint.Style.FILL_AND_STROKE
                canvas.drawPath(path(4f, 5f, 16f, 12f, 4f, 19f).apply { close() }, paint)
                canvas.drawLine(19f, 5f, 19f, 19f, paint)
            }
            Glyph.Queue -> {
                canvas.drawLine(4f, 6f, 20f, 6f, paint)
                canvas.drawLine(4f, 11f, 15f, 11f, paint)
                canvas.drawLine(4f, 16f, 11f, 16f, paint)
                canvas.drawPath(path(15f, 14f, 20f, 17.5f, 15f, 21f).apply { close() }, paint)
            }
            Glyph.Note -> {
                canvas.drawPath(path(9f, 17f, 9f, 6f, 19f, 3f, 19f, 14f), paint)
                paint.style = Paint.Style.FILL
                canvas.drawOval(4f, 15f, 10f, 19.5f, paint)
                canvas.drawOval(14f, 12f, 20f, 16.5f, paint)
            }
            Glyph.Active -> {
                canvas.drawLine(5f, 12f, 5f, 18f, paint)
                canvas.drawLine(12f, 6f, 12f, 18f, paint)
                canvas.drawLine(19f, 9f, 19f, 18f, paint)
            }
        }
        canvas.restore()
    }

    private fun path(vararg points: Float): Path = Path().apply {
        moveTo(points[0], points[1])
        for (index in 2 until points.size step 2) lineTo(points[index], points[index + 1])
    }

    override fun setAlpha(alpha: Int) { paint.alpha = alpha }
    override fun setColorFilter(colorFilter: ColorFilter?) { paint.colorFilter = colorFilter }
    @Deprecated("Drawable opacity is no longer used for optimization")
    override fun getOpacity() = PixelFormat.TRANSLUCENT
    override fun getIntrinsicWidth() = size
    override fun getIntrinsicHeight() = size
}
