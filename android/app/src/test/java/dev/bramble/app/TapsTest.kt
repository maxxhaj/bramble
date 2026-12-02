package dev.bramble.app

import android.os.Looper
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.printToString
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.click
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File

/**
 * Taps every button on every screen, the way a finger does (a real touch at the
 * button's centre, so anything drawn on top of it eats the tap just like on a phone),
 * and fails if a tap changes nothing: no message to the VM, no navigation, no visible
 * change. Disabled buttons are listed with the reason they're disabled.
 *
 * Everything the app sends is written to build/sent.jsonl so CI can check each
 * message against the server's ClientMsg types (a wrong shape is dropped by the
 * server: a button that looks like it works but doesn't).
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = SMALL)
class TapsTest {
    @get:Rule val rule = createComposeRule()

    private var gen by mutableIntStateOf(0)
    private var screen: @Composable () -> Unit = { Shell() }
    private val report = mutableListOf<String>()

    @Before fun setup() { loadFixtures() }

    private fun settle() = repeat(3) { shadowOf(Looper.getMainLooper()).idle(); rule.mainClock.advanceTimeBy(600); rule.waitForIdle() }

    private var mounted = false

    private fun mount(prep: () -> Unit, content: @Composable () -> Unit) {
        screen = content
        if (mounted) { reset(prep); return }
        mounted = true
        rule.setContent {
            key(gen) {
                MaterialTheme(colorScheme = darkColorScheme(background = H.BG, surface = H.PANEL, primary = H.ACCENT, onSurface = H.FG)) {
                    Box(Modifier.fillMaxSize().background(H.BG)) { screen() }
                }
            }
        }
        prep(); settle()
    }

    private fun reset(prep: () -> Unit) { loadFixtures(); prep(); gen++; settle() }

    private fun label(n: SemanticsNode): String {
        val c = n.config
        val t = c.getOrNull(SemanticsProperties.Text)?.joinToString(" ")
            ?: c.getOrNull(SemanticsProperties.ContentDescription)?.joinToString(" ")
            ?: n.children.flatMap { it.config.getOrNull(SemanticsProperties.Text) ?: emptyList() }.joinToString(" ")
        return t.ifBlank { "(icon @${n.boundsInRoot.left.toInt()},${n.boundsInRoot.top.toInt()})" }
    }

    private fun state(): String = buildString {
        append(Link.sent.size).append('|').append(Nav.tab).append('|').append(Nav.web).append('|').append(Nav.file)
        append('|').append(WS.menu).append('|').append(WS.launch).append('|').append(Link.openSession).append('|').append(Link.openRun)
        // sheets/popups are their own roots
        append('|').append(Link.toast).append('#').append(Link.said)
        // a share sheet / browser / settings intent counts as doing something
        append('|').append(shadowOf(org.robolectric.RuntimeEnvironment.getApplication()).nextStartedActivity?.toString())
        append('|').append(rule.onAllNodes(isRoot(), useUnmergedTree = true).printToString(Int.MAX_VALUE))
        // and what it looks like: a chip that turns red is a change even if the tree isn't
        // (only the main window: capturing popup windows times out under Robolectric)
        runCatching {
            val img = rule.onAllNodes(isRoot())[0].captureToImage().asAndroidBitmap()
            val px = IntArray(img.width * img.height); img.getPixels(px, 0, img.width, 0, 0, img.width, img.height)
            append('|').append(px.contentHashCode())
        }
    }

    private val clickable = SemanticsMatcher("clickable") { it.config.contains(SemanticsActions.OnClick) }

    /** Tap every clickable on [name], one at a time from a fresh screen. Returns dead taps. */
    private fun sweep(name: String, skip: Set<String> = emptySet(), prep: () -> Unit = {}, content: @Composable () -> Unit): List<String> {
        mount(prep, content)
        val count = rule.onAllNodes(clickable, useUnmergedTree = true).fetchSemanticsNodes().size
        val dead = mutableListOf<String>()
        for (i in 0 until count) {
            reset(prep)
            val nodes = rule.onAllNodes(clickable, useUnmergedTree = true).fetchSemanticsNodes()
            if (i >= nodes.size) break
            val n = nodes[i]
            val l = label(n)
            if (l in skip) continue
            // text fields: a tap focuses them and opens the keyboard (no keyboard under Robolectric)
            if (n.config.contains(SemanticsActions.SetText)) continue
            // the chip that's already picked / the tab you're on: tapping it again is a no-op by design
            if (n.config.getOrNull(SemanticsProperties.Selected) == true) { report += "$name  ·  \"$l\"  already selected"; continue }
            if (n.config.contains(SemanticsProperties.Disabled)) { report += "$name  ·  \"$l\"  disabled (Link.up=${Link.up})"; continue }
            val b = n.boundsInRoot
            val root = rule.onAllNodes(isRoot()).fetchSemanticsNodes().first().boundsInRoot
            if (b.width <= 0f || b.height <= 0f || b.right <= root.left + 1 || b.left >= root.right - 1 || b.bottom <= root.top + 1 || b.top >= root.bottom - 1) continue // off screen: closed drawer, scrolled rows
            val before = state()
            val sentBefore = Link.sent.size
            // a real finger: tap at the centre, so an overlay on top takes the tap like on a device
            rule.onAllNodes(clickable, useUnmergedTree = true)[i].performTouchInput { click() }
            settle()
            val after = state()
            val sentNow = Link.sent.drop(sentBefore)
            val what = when {
                sentNow.isNotEmpty() -> "sent " + sentNow.joinToString(", ") { it.take(80) }
                before != after -> "ui changed"
                else -> "NOTHING"
            }
            report += "$name  ·  \"$l\"  →  $what"
            if (what == "NOTHING") dead += "$name: \"$l\""
        }
        return dead
    }

    /** bottom-bar items: covered by an open sheet, a real finger lands on the sheet instead */
    private val UNDER = Tab.entries.map { it.label }.toSet() + "more"

    @Test fun everyButtonDoesSomething() {
        val dead = mutableListOf<String>()
        // the selected tab and the drawer scrim legitimately do nothing when tapped again
        for (t in Tab.entries) {
            dead += sweep("tab ${t.label}", skip = setOf(t.label), prep = { Nav.tab = t }) { Shell() }
        }
        dead += sweep("more sheet", skip = UNDER + "Close sheet", prep = { Nav.tab = Tab.Home }) { Shell(startMore = true) }
        dead += sweep("launcher", skip = UNDER + "Close sheet", prep = { WS.launch = "fix the tests" }) { Shell() }
        dead += sweep("session menu", skip = UNDER + "Close sheet", prep = { WS.menu = Link.tmux.firstOrNull() }) { Shell() }
        dead += sweep("file", prep = { Nav.file = "/home/herd/work/bramble/crates/bramble-core/src/lib.rs" }) { Nav.file?.let { FileView(it) { Nav.file = null } } }
        File("build").mkdirs()
        File("build/taps.txt").writeText(report.joinToString("\n") + "\n\nDEAD:\n" + dead.joinToString("\n") + "\n")
        File("build/sent.jsonl").appendText(Link.sent.joinToString("\n") + "\n")
        assertTrue("dead buttons:\n" + dead.joinToString("\n"), dead.isEmpty())
    }
}
