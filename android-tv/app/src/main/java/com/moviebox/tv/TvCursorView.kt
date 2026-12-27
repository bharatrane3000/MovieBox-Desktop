package com.moviebox.tv

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.util.AttributeSet
import android.view.View

class TvCursorView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
) : View(context, attrs) {

    var cursorX: Float = -1f
    var cursorY: Float = -1f
    var cursorActive: Boolean = false

    private val glowPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(120, 244, 63, 94)
        style = Paint.Style.FILL
    }
    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(235, 244, 63, 94)
        style = Paint.Style.FILL
    }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        style = Paint.Style.STROKE
        strokeWidth = 3f * resources.displayMetrics.density
    }

    fun moveBy(dx: Float, dy: Float): Boolean {
        if (width <= 0 || height <= 0) return false
        if (cursorX < 0f || cursorY < 0f) {
            cursorX = width / 2f
            cursorY = height / 2f
        }
        val hitTop = (cursorY + dy) <= 4f && dy < 0f
        cursorX = (cursorX + dx).coerceIn(8f, (width - 8).toFloat())
        cursorY = (cursorY + dy).coerceIn(8f, (height - 8).toFloat())
        invalidate()
        return hitTop
    }

    fun ensureCentered() {
        if (width > 0 && height > 0 && (cursorX < 0f || cursorY < 0f)) {
            cursorX = width / 2f
            cursorY = height / 2f
            invalidate()
        }
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        if (!cursorActive) return
        ensureCentered()
        val d = resources.displayMetrics.density
        canvas.drawCircle(cursorX, cursorY, 16f * d, glowPaint)
        canvas.drawCircle(cursorX, cursorY, 9f * d, fillPaint)
        canvas.drawCircle(cursorX, cursorY, 9f * d, strokePaint)
    }
}
