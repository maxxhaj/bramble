package dev.bramble.app

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.text.InputType
import android.view.GestureDetector
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.OverScroller
import kotlin.math.abs
import kotlin.math.floor
import kotlin.math.roundToInt

/**
 * Draws Link.term and sends keys. A plain View (like Termux) because the IME
 * needs a raw InputConnection: no autocorrect, every key goes straight out.
 */
class TermView(ctx: Context) : View(ctx) {
    private val prefs = ctx.getSharedPreferences("bramble", 0)
    private var fontPx = prefs.getFloat("font", 13f * resources.displayMetrics.scaledDensity)
    private val regular: Typeface = runCatching { androidx.core.content.res.ResourcesCompat.getFont(ctx, R.font.krypton_regular) }.getOrNull() ?: Typeface.MONOSPACE
    private val bold: Typeface = runCatching { androidx.core.content.res.ResourcesCompat.getFont(ctx, R.font.krypton_bold) }.getOrNull() ?: Typeface.create(Typeface.MONOSPACE, Typeface.BOLD)
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { typeface = regular }
    private val bgPaint = Paint()
    private var cw = 0f
    private var ch = 0f
    private var ascent = 0f
    private var sentCols = 0
    private var sentRows = 0

    /** Sticky modifiers from the key bar; cleared after the next key. */
    var ctrl = false
    var alt = false
    var onMods: () -> Unit = {}

    private val fg = 0xFFDCD6D0.toInt()
    private val bg = 0xFF070707.toInt()
    private val cursorColor = 0xFFC8443D.toInt()

    init {
        isFocusable = true
        isFocusableInTouchMode = true
        measureFont()
    }

    private fun measureFont() {
        paint.textSize = fontPx
        // Robolectric (and a broken font) can report 0 metrics; a 0 cell
        // height turned one drag into Int.MAX arrow keys.
        cw = paint.measureText("M").takeIf { it > 0.5f } ?: (fontPx * 0.6f)
        val fm = paint.fontMetrics
        ascent = (-fm.ascent).takeIf { it > 0.5f } ?: (fontPx * 0.9f)
        ch = (fm.descent - fm.ascent).takeIf { it > 0.5f } ?: (fontPx * 1.2f)
    }

    private val sp = resources.displayMetrics.scaledDensity

    private val fontChosen = prefs.contains("font")

    /** Biggest font that still leaves 56 columns across, so Claude Code's boxes and tables never wrap or clip. */
    private fun maxFont(w: Int = width): Float {
        val perPx = cw / fontPx
        val by56 = if (w > 0) w / (56f * perPx) else Float.MAX_VALUE
        return maxOf(6f * sp, minOf(28f * sp, by56))
    }

    override fun onSizeChanged(w: Int, h: Int, ow: Int, oh: Int) {
        // first run: pick the font that gives ~64 columns; later (rotation, fold): never fewer than 56
        if (!fontChosen && w > 0) { fontPx = (w / (64f * cw / fontPx)).coerceIn(6f * sp, 14f * sp); measureFont() }
        if (fontPx > maxFont(w)) { fontPx = maxFont(w); measureFont() }
        // The keyboard slides in over ~250 ms and resizes us every frame: tell tmux once,
        // after it settles, instead of reflowing the session 15 times mid-animation.
        removeCallbacks(settle)
        if (ow == 0 || w != ow) sendSize() else postDelayed(settle, 160)
    }

    private val settle = Runnable { sendSize() }

    private fun sendSize() {
        if (width == 0 || height == 0 || Link.openSession == null) return
        val cols = floor(width / cw).toInt().coerceIn(20, 400)
        val rows = floor(height / ch).toInt().coerceIn(5, 200)
        if (cols != sentCols || rows != sentRows) {
            sentCols = cols; sentRows = rows
            Link.resize(cols, rows)
        }
    }

    /** Re-send our size, e.g. when a new session opens in this view. */
    fun resync() { sentCols = 0; sentRows = 0; sendSize() }

    override fun onDraw(c: Canvas) {
        // stay inside our own bounds: drawColor ignores them where the canvas isn't clipped
        c.clipRect(0, 0, width, height)
        bgPaint.color = bg
        c.drawRect(0f, 0f, width.toFloat(), height.toFloat(), bgPaint)
        val t = Link.term
        // the session can be wider than the screen (view-only next to the Mac): shrink to fit, never cut off
        // Only the width may shrink the text. A shorter view (keyboard up, before tmux has
        // answered the resize) keeps the font and keeps the bottom rows in view instead.
        val fit = if (t.cols > 0) minOf(1f, width / (t.cols * cw)) else 1f
        val over = t.rows * ch * fit - height
        c.save()
        if (over > 0f) c.translate(0f, -over)
        c.scale(fit, fit)
        if (scroller.computeScrollOffset()) { histPx = scroller.currY.toFloat(); postInvalidateOnAnimation() }
        histPx = histPx.coerceIn(0f, maxHistPx())
        val shift = histPx
        val up = (shift / ch).toInt()
        if (Link.histUp != up) post { Link.histUp = up }
        if (shift > 0f) {
            // history wrapped to our width, bottom line sits right above the live screen
            val wrapped = wrappedHist()
            paint.typeface = regular; paint.textSkewX = 0f; paint.isUnderlineText = false; paint.isStrikeThruText = false
            paint.color = 0xFFB9B2AB.toInt(); paint.alpha = 0xFF
            val first = floor(shift / ch).toInt() + 1
            for (k in 1..first) {
                val idx = wrapped.size - k
                if (idx < 0) break
                val y = shift - k * ch
                if (y + ch < 0 || y > height) continue
                c.drawText(wrapped[idx], 0f, y + ascent, paint)
            }
        }
        c.translate(0f, shift)
        for (r in 0 until t.rows) {
            val line = t.lines.getOrNull(r) ?: continue
            val y = r * ch
            var col = 0
            for (cell in line) {
                val x = col * cw
                val inv = cell.flags and Term.INVERSE != 0
                var f = Term.argb(cell.fg, fg)
                var b = Term.argb(cell.bg, bg)
                if (inv) { val s = f; f = b; b = s }
                val wcells = if (cell.wide) 2 else 1
                if (b != bg) {
                    bgPaint.color = b
                    c.drawRect(x, y, x + cw * wcells, y + ch, bgPaint)
                }
                if (cell.text.isNotEmpty() && cell.text != " ") {
                    paint.color = f
                    paint.alpha = if (cell.flags and Term.DIM != 0) 0x99 else 0xFF
                    paint.typeface = if (cell.flags and Term.BOLD != 0) bold else regular
                    paint.textSkewX = if (cell.flags and Term.ITALIC != 0) -0.2f else 0f
                    paint.isUnderlineText = cell.flags and Term.UNDERLINE != 0
                    paint.isStrikeThruText = cell.flags and Term.STRIKE != 0
                    c.drawText(cell.text, x, y + ascent, paint)
                }
                col++
            }
        }
        if (t.curVisible && t.offset == 0 && t.rows > 0) {
            bgPaint.color = cursorColor
            bgPaint.alpha = 0xAA
            c.drawRect(t.curCol * cw, t.curRow * ch, (t.curCol + 1) * cw, (t.curRow + 1) * ch, bgPaint)
            bgPaint.alpha = 0xFF
        }
    }

    // ---- local scrollback: pixels scrolled up into Link.hist (0 = live)
    private var histPx = 0f
    private val scroller = OverScroller(ctx)
    private var wrapKey: Any? = null
    private var wrapCache: List<String> = emptyList()
    private fun cols() = if (cw > 0) floor(width / cw).toInt().coerceAtLeast(20) else 80
    private fun wrappedHist(): List<String> {
        val h = Link.hist; val n = cols()
        val key = System.identityHashCode(h) to n
        if (key != wrapKey) {
            val out = ArrayList<String>(h.size)
            for (l in h) { val s = l.trimEnd(); if (s.isEmpty()) out.add("") else s.chunked(n).forEach { out.add(it) } }
            wrapCache = out; wrapKey = key
        }
        return wrapCache
    }
    private fun maxHistPx() = wrappedHist().size * ch
    val scrolled get() = histPx > 0f
    fun toLive() { scroller.forceFinished(true); histPx = 0f; invalidate() }
    private fun scrollBy(dy: Float) {
        // finger down (dy < 0) = older lines
        if (histPx == 0f && dy < 0 && System.currentTimeMillis() - Link.histAt > 3000) Link.fetchHistory()
        histPx = (histPx - dy).coerceIn(0f, maxHistPx())
        // near the top of what we have: ask for more (tmux keeps up to its history-limit)
        if (histPx > maxHistPx() - height && System.currentTimeMillis() - Link.histAt > 3000) Link.fetchHistory()
        invalidate()
    }

    // ---- touch: tap = keyboard, drag = scrollback (or arrows in full-screen apps), pinch = font size
    private var scrollAcc = 0f
    private val scale = ScaleGestureDetector(ctx, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
        override fun onScale(d: ScaleGestureDetector): Boolean {
            fontPx = (fontPx * d.scaleFactor).coerceIn(6f * sp, maxFont())
            measureFont(); invalidate()
            return true
        }
        override fun onScaleEnd(d: ScaleGestureDetector) {
            prefs.edit().putFloat("font", fontPx).apply()
            sendSize()
        }
    })
    private val gestures = GestureDetector(ctx, object : GestureDetector.SimpleOnGestureListener() {
        override fun onDown(e: MotionEvent): Boolean { scroller.forceFinished(true); return true }
        override fun onFling(e1: MotionEvent?, e2: MotionEvent, vx: Float, vy: Float): Boolean {
            if (Link.term.mouse && !scale.isInProgress) {
                // momentum for programs that scroll themselves: a burst of wheel events
                wheel((-vy / (ch * 9)).toInt().coerceIn(-60, 60))
                return true
            }
            if (Link.term.altScreen || scale.isInProgress) return false
            scroller.fling(0, histPx.toInt(), 0, vy.toInt(), 0, 0, 0, maxHistPx().toInt())
            postInvalidateOnAnimation()
            return true
        }
        override fun onSingleTapUp(e: MotionEvent): Boolean { showKeyboard(); return true }
        override fun onScroll(e1: MotionEvent?, e2: MotionEvent, dx: Float, dy: Float): Boolean {
            if (scale.isInProgress) return true
            if (Link.term.mouse) {
                // the program (Claude Code, vim, less) asked for the mouse: scroll it with wheel events,
                // as the Mac does; arrow keys would move its input history instead of the page
                scrollAcc += dy
                val k = (scrollAcc / ch).toInt()
                if (k != 0) { scrollAcc -= k * ch; wheel(k) }
                return true
            }
            if (!Link.term.altScreen) { scrollBy(dy); return true }
            scrollAcc += dy
            val n = (scrollAcc / ch).toInt()
            if (n == 0) return true
            scrollAcc -= n * ch
            val t = Link.term
            if (t.altScreen) {
                // vim/less: finger up = move down, like scrolling a page.
                repeat(minOf(abs(n), 60)) { send(if (n > 0) "\u001b[B" else "\u001b[A") }
            } else {
                val off = (t.offset - n).coerceIn(0, t.history)
                if (off != t.offset) Link.scroll(off)
            }
            return true
        }
    })

    override fun onTouchEvent(e: MotionEvent): Boolean {
        scale.onTouchEvent(e)
        gestures.onTouchEvent(e)
        return true
    }

    /** n > 0: content moves up (finger up, button 65); n < 0: older content (button 64). SGR mouse report in the middle of the view. */
    private fun wheel(n: Int) {
        if (n == 0) return
        val t = Link.term
        val col = (t.cols / 2).coerceAtLeast(1); val row = (t.rows / 2).coerceAtLeast(1)
        val b = if (n > 0) 65 else 64
        val one = "\u001b[<$b;$col;${row}M"
        Link.input(one.repeat(minOf(abs(n), 12)).toByteArray())
    }

    fun showKeyboard() {
        requestFocus()
        val imm = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        imm.showSoftInput(this, InputMethodManager.SHOW_IMPLICIT)
    }

    // ---- keys
    fun send(s: String) {
        // Typing jumps back to live output.
        if (Link.term.offset != 0) Link.scroll(0)
        if (histPx > 0f) toLive()
        Link.input(s.toByteArray())
    }

    /** Text from the IME or the key bar, with sticky ctrl/alt applied once. */
    fun type(s: String) {
        var out = s
        if (ctrl && s.length == 1) {
            val c = s[0].lowercaseChar()
            out = when (c) {
                in 'a'..'z' -> (c - 'a' + 1).toChar().toString()
                ' ', '2', '@' -> "\u0000"
                '[', '3' -> "\u001b"
                '\\', '4' -> "\u001c"
                ']', '5' -> "\u001d"
                '/', '7', '_' -> "\u001f"
                else -> s
            }
        }
        if (alt) out = "\u001b" + out
        if (ctrl || alt) { ctrl = false; alt = false; onMods() }
        send(out)
    }

    override fun onCheckIsTextEditor() = true

    override fun onCreateInputConnection(info: EditorInfo): InputConnection {
        info.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS or
            InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
        info.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN or
            EditorInfo.IME_ACTION_NONE
        return object : BaseInputConnection(this, false) {
            override fun commitText(text: CharSequence, pos: Int): Boolean {
                val s = text.toString().replace('\n', '\r')
                if (s.isNotEmpty()) type(s)
                return true
            }
            override fun deleteSurroundingText(before: Int, after: Int): Boolean {
                repeat(before.coerceAtLeast(1)) { send("\u007f") }
                return true
            }
            override fun sendKeyEvent(e: KeyEvent): Boolean {
                if (e.action == KeyEvent.ACTION_DOWN) onKeyDown(e.keyCode, e)
                return true
            }
        }
    }

    override fun onKeyDown(code: Int, e: KeyEvent): Boolean {
        val seq = when (code) {
            KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> "\r"
            KeyEvent.KEYCODE_DEL -> "\u007f"
            KeyEvent.KEYCODE_FORWARD_DEL -> "\u001b[3~"
            KeyEvent.KEYCODE_TAB -> "\t"
            KeyEvent.KEYCODE_ESCAPE -> "\u001b"
            KeyEvent.KEYCODE_DPAD_UP -> "\u001b[A"
            KeyEvent.KEYCODE_DPAD_DOWN -> "\u001b[B"
            KeyEvent.KEYCODE_DPAD_RIGHT -> "\u001b[C"
            KeyEvent.KEYCODE_DPAD_LEFT -> "\u001b[D"
            KeyEvent.KEYCODE_MOVE_HOME -> "\u001b[H"
            KeyEvent.KEYCODE_MOVE_END -> "\u001b[F"
            KeyEvent.KEYCODE_PAGE_UP -> "\u001b[5~"
            KeyEvent.KEYCODE_PAGE_DOWN -> "\u001b[6~"
            KeyEvent.KEYCODE_BACK -> return super.onKeyDown(code, e)
            else -> null
        }
        if (seq != null) { send(seq); return true }
        // Hardware keyboards: ctrl+letter and printable keys.
        val u = e.getUnicodeChar(e.metaState and KeyEvent.META_CTRL_MASK.inv())
        if (u != 0) {
            if (e.isCtrlPressed) ctrl = true
            if (e.isAltPressed) alt = true
            type(String(Character.toChars(u)))
            return true
        }
        return super.onKeyDown(code, e)
    }

    @Suppress("unused")
    private fun px(dp: Float) = (dp * resources.displayMetrics.density).roundToInt()
}
