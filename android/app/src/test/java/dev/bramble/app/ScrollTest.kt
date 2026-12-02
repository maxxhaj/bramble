package dev.bramble.app

import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import org.robolectric.RuntimeEnvironment
import org.json.JSONObject
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * A finger drag on the terminal must scroll the program that owns the mouse
 * (Claude Code, vim, less) with SGR wheel reports, like the Mac does, and must
 * never send arrow keys there (those move Claude Code's input history).
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ScrollTest {
    private lateinit var v: TermView

    @Before fun setup() {
        Link.test = true
        Link.sent.clear()
        Link.openSession = 7
        v = TermView(RuntimeEnvironment.getApplication())
        v.measure(View.MeasureSpec.makeMeasureSpec(1080, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(1800, View.MeasureSpec.EXACTLY))
        v.layout(0, 0, 1080, 1800)
    }

    /** Bytes of every Input message sent so far, as one string. */
    private fun typed(): String = Link.sent.mapNotNull { runCatching { JSONObject(it).optJSONObject("Input") }.getOrNull() }
        .joinToString("") { o -> val a = o.getJSONArray("data"); String(ByteArray(a.length()) { a.getInt(it).toByte() }) }

    private fun drag(fromY: Float, toY: Float, steps: Int = 12, slow: Boolean = true) {
        val t0 = SystemClock.uptimeMillis()
        val dt = if (slow) 40L else 4L
        v.dispatchTouchEvent(MotionEvent.obtain(t0, t0, MotionEvent.ACTION_DOWN, 540f, fromY, 0))
        for (i in 1..steps) {
            val y = fromY + (toY - fromY) * i / steps
            v.dispatchTouchEvent(MotionEvent.obtain(t0, t0 + i * dt, MotionEvent.ACTION_MOVE, 540f, y, 0))
        }
        v.dispatchTouchEvent(MotionEvent.obtain(t0, t0 + (steps + 1) * dt, MotionEvent.ACTION_UP, 540f, toY, 0))
        shadowOf(Looper.getMainLooper()).idle()
    }

    @Test fun dragWithMouseSendsWheelNotArrows() {
        Link.term.mouse = true; Link.term.altScreen = true
        drag(1400f, 400f) // finger up: newer content, button 65
        val up = typed()
        assertTrue("finger up must send wheel-down reports, got ${up.take(80)}", Regex("\u001b\\[<65;\\d+;\\d+M").containsMatchIn(up))
        assertTrue("no arrow keys while the program owns the mouse", !up.contains("\u001b[A") && !up.contains("\u001b[B"))
        Link.sent.clear()
        drag(400f, 1400f) // finger down: older content, button 64
        val down = typed()
        assertTrue("finger down must send wheel-up reports, got ${down.take(80)}", Regex("\u001b\\[<64;\\d+;\\d+M").containsMatchIn(down))
    }

    @Test fun flingWithMouseSendsABurst() {
        Link.term.mouse = true; Link.term.altScreen = true
        drag(1500f, 300f, steps = 4, slow = false)
        val n = Regex("\u001b\\[<65;").findAll(typed()).count()
        assertTrue("a fling should keep scrolling (got $n wheel reports)", n >= 3)
    }

    @Test fun altScreenWithoutMouseUsesArrows() {
        Link.term.mouse = false; Link.term.altScreen = true
        drag(1400f, 400f)
        val s = typed()
        assertTrue("alt-screen app without mouse scrolls with arrows, got ${s.take(40)}", s.contains("\u001b[B"))
        assertTrue("and no wheel reports", !s.contains("\u001b[<"))
    }
}
